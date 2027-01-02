use marmor_core::fmath::Fmath;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};

const BEZEL: &str = r#"
host = cyl(0.12, 0.10, segs=96)
trim = surface_trim(host, [(-0.045,-0.16,0),(0.045,-0.16,0)],
    [(-0.005,0),(0.005,0),(0.004,0.004),(-0.004,0.004)],
    dir="+y", limit=0.08, tolerance=0.00015, step=0.02)
"#;

const BENT_TRIM: &str = r#"
host = sphere(0.14)
trim = surface_trim(host, [(-0.045,-0.18,-0.012),(-0.012,-0.18,0.024),(0.048,-0.18,0.017)],
    [(-0.005,0),(0.005,0),(0.005,0.003),(0.002,0.003),(0.002,0.006),(-0.005,0.006)],
    dir="+y", limit=0.1, tolerance=0.0002, step=0.02)
"#;

#[test]
fn two_profiles_follow_their_hosts_and_stay_manifold() {
    for (source, height) in [(BEZEL, 0.004_f64), (BENT_TRIM, 0.006_f64)] {
        let mut scene = Scene::new();
        scene.strict_manifold = true;
        let observation =
            eval_script(&mut scene, Dialect::Pipe, source).expect("valid surface trim");
        assert!(observation.ok, "{}", observation.text);
        assert!(
            observation.text.contains("probe error"),
            "{}",
            observation.text
        );
        let mesh = scene.get_part("trim").expect("trim");
        let host = marmor_core::bvh::TriBvh::build(scene.get_part("host").expect("host"));
        let mut min = f64::INFINITY;
        let mut max = f64::NEG_INFINITY;
        for point in &mesh.verts {
            let hit = host
                .raycast(
                    marmor_core::math::Vec3::new(point.x, -0.25, point.z),
                    marmor_core::math::Vec3::Y,
                    None,
                )
                .expect("host under vertex");
            let protrusion = hit.point.y - point.y;
            min = min.fmin(protrusion);
            max = max.fmax(protrusion);
        }
        assert!(min.abs() < 1e-8, "backing gap {min}");
        assert!((max - height).abs() < 1e-8, "profile height {max}");
        assert!(scene
            .get_invariants("trim")
            .expect("invariants")
            .is_valid_solid());
        assert!(mesh.faces.iter().all(|face| face.uvs.len() == 3));
    }
}

/// The report is checked from outside: every edge midpoint and centroid of the finished trim is
/// measured against the host again.
#[test]
fn refinement_meets_the_tolerance_and_the_step_it_reports() {
    use marmor_core::math::Vec3;
    use marmor_core::surface_trim::{surface_trim, TrimOptions};

    let mut scene = Scene::new();
    eval_script(&mut scene, Dialect::Pipe, "host = sphere(0.14, segs=96, rings=64)").expect("host");
    let host = scene.get_part("host").expect("host");
    let guide = [Vec3::new(-0.06, -0.18, -0.01), Vec3::new(0.06, -0.18, 0.02)];
    let profile = [(-0.006, 0.0), (0.006, 0.0), (0.004, 0.004), (-0.004, 0.004)];
    let build = |tolerance: f64, step: f64| {
        let options = TrimOptions { direction: Vec3::Y, limit: 0.15, tolerance, step, max_triangles: 16_000, closed: false, sections: vec![] };
        surface_trim(host, &guide, &profile, &options, 1).expect("trim")
    };
    let bvh = marmor_core::bvh::TriBvh::build(host);
    let depth = |p: Vec3| bvh.raycast(Vec3::new(p.x, -0.25, p.z), Vec3::Y, None).expect("host behind the probe").point.y;
    let (tolerance, step) = (0.0001, 0.03);
    let (mesh, report) = build(tolerance, step);
    let mut worst = 0.0_f64;
    for face in &mesh.faces {
        let [a, b, c]: [Vec3; 3] = std::array::from_fn(|i| mesh.verts[face.verts[i]]);
        for probe in [&[a, b][..], &[b, c], &[c, a], &[a, b, c]] {
            let n = probe.len() as f64;
            let middle = probe.iter().fold(Vec3::ZERO, |sum, p| sum + *p) / n;
            let host_there = probe.iter().map(|p| depth(*p)).sum::<f64>() / n;
            worst = worst.fmax((depth(middle) - host_there).abs());
            if let [p, q] = probe {
                let span = ((p.x - q.x).powi(2) + (p.z - q.z).powi(2)).sqrt();
                assert!(span <= step + 1e-9, "edge span {span} over the step {step}");
            }
        }
    }
    assert!(worst <= tolerance + 1e-9, "deviation {worst} over the tolerance {tolerance}");
    assert!((worst - report.max_probe_error).abs() < 1e-9, "measured {worst}, reported {}", report.max_probe_error);
    assert_eq!(report.triangles, mesh.faces.len());
    let (_, loose) = build(0.01, step);
    assert!(loose.max_probe_error > tolerance, "this host needs refinement to meet the tolerance");
    assert!(report.triangles > loose.triangles, "{} triangles, {} without refinement", report.triangles, loose.triangles);
}

/// A step much smaller than the mitre of a corner used to put rings inside the mitre, and the
/// sweep refused the whole guide.
#[test]
fn a_small_step_keeps_sharp_corners() {
    for (guide, genus) in [
        ("[(-0.05,-0.08,0),(0,-0.08,0),(0,-0.08,0.05)]", 0),
        ("[(-0.03,-0.08,-0.02),(0.03,-0.08,-0.02),(0.03,-0.08,0.02),(-0.03,-0.08,0.02),(-0.03,-0.08,-0.02)]", 1),
    ] {
        let source = format!(
            r#"
host = box(0.2,0.1,0.2)
trim = surface_trim(host, {guide}, [(-0.005,0),(0.005,0),(0.005,0.003),(-0.005,0.003)],
    dir="+y", limit=0.04, tolerance=0.0001, step=0.0025, sections=[(0,1,1),(0.3,1.4,1),(1,1,1)])
"#
        );
        let mut scene = Scene::new();
        scene.strict_manifold = true;
        eval_script(&mut scene, Dialect::Pipe, &source).expect("small steps at a corner");
        let invariants = scene.get_invariants("trim").expect("invariants");
        assert!(invariants.is_valid_solid());
        assert_eq!(invariants.genus, genus);
    }
}

#[test]
fn missing_host_and_budget_overflow_roll_back() {
    let mut scene = Scene::new();
    eval_script(&mut scene, Dialect::Pipe, "existing = box(1,1,1)").expect("original scene");
    let rev = scene.revision();
    for (source, expected) in [
        (BEZEL.replace("limit=0.08", "limit=0.01"), "missed"),
        (
            BEZEL.replace("step=0.02", "step=0.001, max_triangles=24"),
            "triangle budget",
        ),
    ] {
        let err = eval_script(&mut scene, Dialect::Pipe, &source).expect_err("invalid trim");
        assert!(err.contains(expected), "{err}");
        assert_eq!(scene.revision(), rev);
        assert_eq!(scene.part_names(), ["existing"]);
    }
}

#[test]
fn a_closed_guide_replays_with_identical_geometry() {
    let source = r#"
host = box(0.2,0.1,0.2)
trim = surface_trim(host, [(-0.03,-0.08,-0.02),(0.03,-0.08,-0.02),
    (0.03,-0.08,0.02),(-0.03,-0.08,0.02),(-0.03,-0.08,-0.02)],
    [(-0.002,0),(0.002,0),(0.002,0.003),(-0.002,0.003)],
    dir="+y", limit=0.04, tolerance=0.0001, step=0.03)
"#;
    let build = || {
        let mut scene = Scene::new();
        scene.strict_manifold = true;
        eval_script(&mut scene, Dialect::Pipe, source).expect("closed trim");
        assert_eq!(scene.get_invariants("trim").expect("invariants").genus, 1);
        marmor_core::PolyMesh::clone(scene.get_part("trim").expect("trim"))
    };
    let (first, second) = (build(), build());
    assert_eq!(first.verts, second.verts);
    assert_eq!(first.faces.len(), second.faces.len());
    for (left, right) in first.faces.iter().zip(&second.faces) {
        assert_eq!(left.verts, right.verts);
        assert_eq!(left.uvs, right.uvs);
    }
}

#[test]
fn sections_keep_exact_width_and_height_at_nongrid_stations() {
    let source = r#"
host = box(0.2,0.1,0.2)
trim = surface_trim(host, [(-0.04,-0.08,0),(0.04,-0.08,0)],
    [(-0.008,0),(0.008,0),(0.008,0.004),(-0.008,0.004)],
    dir="+y", limit=0.04, tolerance=0.0001, step=0.02,
    sections=[(0,0.5,0.25),(0.37,1.5,2.5),(1,0.75,0.5)])
"#;
    let mut scene = Scene::new();
    scene.strict_manifold = true;
    eval_script(&mut scene, Dialect::Pipe, source).expect("trim with width and height stations");
    let mesh = scene.get_part("trim").expect("trim");
    for (fraction, width, height) in [
        (0.0, 0.004, 0.001),
        (0.37, 0.012, 0.010),
        (1.0, 0.006, 0.002),
    ] {
        let x = -0.04 + 0.08 * fraction;
        assert!(
            mesh.verts.iter().any(|p| {
                (p.x - x).abs() < 1e-9
                    && (p.z.abs() - width).abs() < 1e-9
                    && (p.y + 0.05 + height).abs() < 1e-9
            }),
            "missing crest vertex at {fraction}"
        );
        assert!(
            mesh.verts.iter().any(|p| {
                (p.x - x).abs() < 1e-9
                    && (p.z.abs() - width).abs() < 1e-9
                    && (p.y + 0.05).abs() < 1e-9
            }),
            "missing backing vertex at {fraction}"
        );
    }
}

#[test]
fn scalar_material_presets_populate_pbr_and_allow_overrides() {
    let source = r#"
gem = sphere(0.01) | mat("my_ruby", preset="ruby")
gold_part = box(0.02, 0.02, 0.02, at=(0.05,0,0)) | mat("my_gold", preset="gold", roughness=0.25)
cloth = box(0.02, 0.02, 0.02, at=(0.10,0,0)) | mat("my_velvet", preset="velvet")
"#;
    let mut scene = Scene::new();
    scene.strict_manifold = true;
    eval_script(&mut scene, Dialect::Pipe, source).expect("scalar material presets");

    let gem = scene.get_part("gem").expect("gem");
    assert_eq!(gem.materials[0].name, "my_ruby");
    assert!(gem.materials[0].transmission > 0.3);
    assert!((gem.materials[0].ior - 1.77).abs() < 1e-4);
    assert!(gem.materials[0].maps.as_ref().expect("clearcoat maps").clearcoat > 0.5);

    let gold = scene.get_part("gold_part").expect("gold");
    assert_eq!(gold.materials[0].name, "my_gold");
    assert!(gold.materials[0].metallic > 0.9);
    assert!((gold.materials[0].roughness - 0.25).abs() < 1e-4);

    let cloth = scene.get_part("cloth").expect("cloth");
    assert_eq!(cloth.materials[0].name, "my_velvet");
    assert!(cloth.materials[0].maps.as_ref().expect("sheen maps").finish.has_sheen());

    let glb = scene.export_scene_glb_bytes(true).expect("glb export with presets");
    assert!(glb.starts_with(b"glTF"));
}

/// One changed value must not switch the others of the preset off.
#[test]
fn a_preset_keeps_what_the_call_does_not_change() {
    let source = r#"
a = box(1,1,1) | mat("a", preset="ruby", clearcoat_roughness=0.3)
b = box(1,1,1, at=(2,0,0)) | mat("b", preset="ruby", specular=0.5)
c = box(1,1,1, at=(4,0,0)) | mat("c", preset="velvet", clearcoat=0.2)
d = box(1,1,1, at=(6,0,0)) | mat("d", preset="velvet")
"#;
    let mut scene = Scene::new();
    eval_script(&mut scene, Dialect::Pipe, source).expect("presets with one change");
    let maps = |part: &str| scene.get_part(part).expect("part").materials[0].maps.clone().expect("maps");
    assert!((maps("a").clearcoat - 0.65).abs() < 1e-6);
    assert!((maps("a").clearcoat_roughness - 0.3).abs() < 1e-6);
    assert!((maps("b").clearcoat - 0.65).abs() < 1e-6);
    assert!((maps("b").finish.specular - 0.5).abs() < 1e-6);
    assert!((maps("c").clearcoat - 0.2).abs() < 1e-6);
    assert_eq!(maps("c").finish.sheen, maps("d").finish.sheen);
    assert!(maps("c").finish.has_sheen());
}

#[test]
fn a_preset_says_when_its_painted_layers_are_missing() {
    let run = |preset: &str| {
        let mut scene = Scene::new();
        eval_script(&mut scene, Dialect::Pipe, &format!("a = box(1,1,1) | mat(\"m\", preset=\"{preset}\")")).map(|o| o.text)
    };
    assert!(run("painted_steel").expect("painted steel").contains("smart_mat(\"painted_steel\")"));
    assert!(!run("ruby").expect("ruby").contains("smart_mat"));
    let err = run("rubby").expect_err("no such preset");
    assert!(err.contains("ruby") && err.contains("painted_steel"), "{err}");
}
