//! Blender's defaults for the UV and normals operations: a call with no options gives what the
//! same Blender 5.1 operator gives with no options. Anchors are Blender results on the same mesh
//! (the view-dependent projections from Blender's Front view, the one Marmor takes without a view).

use marmor_core::fmath::Fmath;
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
    match eval_script(&mut s, Dialect::Pipe, src) {
        Ok(o) if o.ok => panic!("expected an error for {src}"),
        Ok(o) => o.text,
        Err(e) => e,
    }
}

fn part<'a>(s: &'a Scene, name: &str) -> &'a PolyMesh {
    s.get_part(name).expect("part exists")
}

fn uv_of(m: &PolyMesh, f: usize, c: usize) -> [f64; 2] {
    let p = m.faces[f].uvs[c];
    [f64::from(p[0]), f64::from(p[1])]
}

/// The anchors are corner 0 of face `f` in Blender on the mesh Marmor built before its primitives
/// took Blender's vertex and face order (2026-12-12): matched to any corner of the part.
fn assert_uv(m: &PolyMesh, f: usize, want: [f64; 2]) {
    let hit = (0..m.faces.len()).any(|fi| {
        (0..m.faces[fi].uvs.len()).any(|c| {
            let got = uv_of(m, fi, c);
            (got[0] - want[0]).abs() < 2e-6 && (got[1] - want[1]).abs() < 2e-6
        })
    });
    assert!(hit, "Blender's face {f} corner 0 UV {want:?}: no corner of the part has it");
}

fn all_uvs(m: &PolyMesh) -> Vec<[f32; 2]> {
    m.faces.iter().flat_map(|f| f.uvs.iter().copied()).collect()
}

#[test]
fn projections_take_blenders_defaults() {
    // Cube Size from the largest side of the bounds (bpy.ops.uv.cube_project()).
    let (s, _) = run("b = box(2, 1, 1) | rot(10,0,30) | uv_project(\"cube\")");
    let b = part(&s, "b");
    assert_uv(b, 0, [0.250609, 0.066635]);
    assert_uv(b, 3, [0.749391, 0.324521]);
    assert_uv(b, 5, [0.564362, 0.249391]);
    // View on Equator from the Front view (bpy.ops.uv.cylinder_project() / sphere_project()).
    let (s, _) = run("b = cyl(1, 2, segs=16) | rot(20,0,7) | uv_project(\"cylinder\")\nc = icosphere(1, subdivs=2) | rot(10,20,30) | uv_project(\"sphere\")");
    let (b, c) = (part(&s, "b"), part(&s, "c"));
    assert_uv(b, 0, [0.821894, 0.030153]);
    assert_uv(b, 3, [0.9707, 0.188147]);
    assert_uv(b, 17, [0.716995, 0.969846]);
    assert_uv(c, 0, [0.757574, 0.876285]);
    assert_uv(c, 3, [0.803566, 0.707786]);
    assert_uv(c, 79, [1.038275, 0.156026]);
    // axis= alone keeps Align to Object; direction="object" is the earlier default.
    let (s, _) = run("a = cyl(1, 2, segs=8) | uv_project(\"cylinder\", axis=\"z\")\nb = cyl(1, 2, segs=8) | uv_project(\"cylinder\", direction=\"object\")");
    assert_eq!(all_uvs(part(&s, "a")), all_uvs(part(&s, "b")));
    // Project from View without a view: the Front view, so u follows x and v follows z.
    let (s, _) = run("b = box(2, 1, 1) | uv_project(\"view\")\nc = box(2, 1, 1) | uv_project(\"view\", view=\"front\")");
    assert_eq!(all_uvs(part(&s, "b")), all_uvs(part(&s, "c")));
}

#[test]
fn unwrap_pack_and_stretch_take_blenders_defaults() {
    // Island unwrap: conformal, packed by bounding box with margin 0.001 scaled.
    let pre = "b = box(1,2,3) | smart_project() | seams_from_islands()";
    let (s, text) = run(&format!("{pre} | unwrap(faces=\"all\")\nc = {} | unwrap(faces=\"all\", method=\"conformal\", fill_holes=false, margin=0.001, margin_method=\"scaled\", shape=\"aabb\")", &pre[4..]));
    assert!(text.contains("unwrap[conformal]"), "{text}");
    assert_eq!(all_uvs(part(&s, "b")), all_uvs(part(&s, "c")));
    // pack_islands(): margin 0.001 scaled.
    let pre = "box(1,2,3) | rot(10,20,30) | smart_project(margin=0.05) | uv_warp(rotate=10)";
    let (s, _) = run(&format!("b = {pre} | pack_islands()\nc = {pre} | pack_islands(margin=0.001, margin_method=\"scaled\")"));
    assert_eq!(all_uvs(part(&s, "b")), all_uvs(part(&s, "c")));
    // minimize_stretch(): Blender's 0 iterations from a script leave the UVs as they are.
    let pre = "box(1,2,3) | smart_project(margin=0.05) | uv_warp(rotate=10, scale=(1.3,0.8))";
    let (s, text) = run(&format!("a = {pre}\nb = {pre} | minimize_stretch()\nc = {pre} | minimize_stretch(5)"));
    assert!(text.contains("0 iterations"), "{text}");
    assert_eq!(all_uvs(part(&s, "a")), all_uvs(part(&s, "b")));
    assert_ne!(all_uvs(part(&s, "a")), all_uvs(part(&s, "c")));
}

#[test]
fn smart_project_and_lightmap_take_blenders_defaults() {
    // Smart UV Project: rotate_method axis_aligned_y stands every box island upright.
    let (s, text) = run("b = box(1,2,3) | smart_project()\nc = box(1,2,3) | smart_project(66, margin=0, margin_method=\"scaled\", rotate_method=\"axis_aligned_y\", area_weight=0)");
    assert!(text.contains("6 island(s)"), "{text}");
    let b = part(&s, "b");
    assert_eq!(all_uvs(b), all_uvs(part(&s, "c")));
    for f in &b.faces {
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for p in &f.uvs {
            lo = [lo[0].fmin(p[0]), lo[1].fmin(p[1])];
            hi = [hi[0].fmax(p[0]), hi[1].fmax(p[1])];
        }
        assert!(hi[1] - lo[1] >= hi[0] - lo[0] - 1e-6, "island lies flat: {lo:?}..{hi:?}");
    }
    // Lightmap Pack: Blender's margin 0.1 insets each face by 1/999 of the square.
    let (s, _) = run("b = box(1,2,3) | lightmap_pack()\nc = box(1,2,3) | lightmap_pack(margin=0.1)");
    let b = part(&s, "b");
    assert_eq!(all_uvs(b), all_uvs(part(&s, "c")));
    assert!(all_uvs(b).iter().all(|p| p[0] >= 0.001 - 1e-6 && p[1] >= 0.001 - 1e-6));
    assert!(err("b = box(1,1,1) | lightmap_pack(margin=0.0005)").contains("between 0.001 and 1"));
}

#[test]
fn normals_tools_take_blenders_defaults() {
    // face_strength(): every face, medium; point_normals(): towards the origin.
    let (s, text) = run("b = box(1,1,1) | face_strength()\nc = box(1,1,1) | move(0,0,2) | point_normals()");
    assert!(text.contains("face_strength: 6 face(s) set to medium"), "{text}");
    let c = part(&s, "c");
    let n = c.compute_corner_normals();
    for (fi, f) in c.faces.iter().enumerate() {
        for (ci, &v) in f.verts.iter().enumerate() {
            let to = (marmor_core::math::Vec3::ZERO - c.verts[v]).normalized();
            assert!(n[fi][ci].dot(to) > 0.99999, "corner {fi}/{ci}");
        }
    }
}

/// The `unwrap[...]` report's angle error (degrees) and flipped-face count.
fn unwrap_report(text: &str) -> (f64, usize) {
    let line = text.lines().find(|l| l.contains("unwrap[conformal]")).unwrap_or_else(|| panic!("no unwrap report: {text}"));
    let field = |k: &str| line.split(k).nth(1).and_then(|r| r.split(|c: char| !(c.is_ascii_digit() || c == '.')).next()).unwrap_or_else(|| panic!("{k} in {line}")).to_string();
    (field("angle_err=").parse().expect("angle_err"), field("flipped=").parse().expect("flipped"))
}

#[test]
fn conformal_unwrap_of_seamed_solids_matches_blender() {
    // Blender 5.1 Unwrap (CONFORMAL, fill_holes off) on the same mesh and seams: no folded face, and
    // the mean corner-angle error is 0.00 (cylinder cut down one side), 11.1 (UV sphere cut along a
    // meridian) and 1.90 degrees (torus cut around the tube and along both equators).
    let (_, text) = run("b = cyl(1, 2, segs=16) | seam(\"sharp\") | seam(\"x>0.999\") | unwrap()");
    let (ang, flipped) = unwrap_report(&text);
    assert!(ang < 0.01 && flipped == 0, "{text}");
    let (_, text) = run("b = sphere(1, segs=16, rings=8) | seam(\"x>-0.001 and x<0.001 and y>0\") | unwrap()");
    let (ang, flipped) = unwrap_report(&text);
    assert!(ang < 12.0 && flipped == 0, "{text}");
    let (_, text) = run("b = torus(1, 0.3, segs=24, rings=12) | seam(\"y>-0.001 and y<0.001 and x>0\") | seam(\"z>-0.001 and z<0.001\") | unwrap()");
    let (ang, flipped) = unwrap_report(&text);
    assert!(ang < 2.0 && flipped == 0, "{text}");
    assert!(text.contains("islands=2"), "{text}");
}

#[test]
fn unwrap_names_islands_that_need_a_seam() {
    // Rims cut but not the side: the side is a closed band (Blender folds it too).
    let (_, text) = run("b = cyl(1, 2, segs=16) | seam(\"sharp\") | unwrap()");
    assert!(text.contains("(16 faces) is a closed band: add a seam along its side"), "{text}");
    // Cut down the side: it opens flat.
    let (_, text) = run("b = cyl(1, 2, segs=16) | seam(\"sharp\") | seam(\"x>0.999\") | unwrap()");
    assert!(!text.contains("closed band"), "{text}");
    // A plate with a bore: the faces around the hole are flat (no note), the bore wall is a band.
    let (_, text) = run("b = box(2, 2, 0.5) | cut(cyl(0.4, 1)) | seam(\"sharp\") | unwrap()");
    assert_eq!(text.matches("closed band").count(), 1, "{text}");
    assert!(text.contains("(32 faces) is a closed band") && !text.contains("handle"), "{text}");
    // A torus cut only around its tube is a closed band.
    let (_, text) = run("b = torus(1, 0.3, segs=24, rings=12) | seam(\"y>-0.001 and y<0.001 and x>0\") | unwrap()");
    assert!(text.contains("is a closed band"), "{text}");
}
