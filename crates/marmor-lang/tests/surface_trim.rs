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
            min = min.min(protrusion);
            max = max.max(protrusion);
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
        scene.get_part("trim").expect("trim").clone()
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
