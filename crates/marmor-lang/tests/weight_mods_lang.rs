//! Edge data and the weight modifiers in Marmor-Pipe (parity backlog F3, G2, G5): `crease`,
//! `bevel_weight`, `bevel(limit=)`, `mask`, `vweight_edit` / `vweight_mix` / `vweight_proximity`
//! and `data_transfer`.

use marmor_core::fmath::Fmath;
use marmor_core::attributes as at;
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

fn w(m: &PolyMesh, name: &str) -> Vec<f64> {
    at::point_weights(m, name).unwrap_or_else(|| panic!("group {name} missing"))
}

#[test]
fn crease_op_matches_the_crease_layer_and_changes_subsurf_volume() {
    let (s, _) = run(
        "a = box(2, 2, 2) | subsurf(2)\n\
         b = box(2, 2, 2) | crease(\"top_rim\", 1) | subsurf(2)\n\
         c = box(2, 2, 2) | attr(\"crease_edge\", 1, domain=\"edge\", sel=\"top_rim\") | subsurf(2)\n\
         d = box(2, 2, 2) | crease(\"all\", 1) | subsurf(2)",
    );
    let (va, vb, vc, vd) = (part(&s, "a").signed_volume(), part(&s, "b").signed_volume(), part(&s, "c").signed_volume(), part(&s, "d").signed_volume());
    assert!(vb > va + 0.1, "a creased rim keeps more volume: {va} vs {vb}");
    assert!((vb - vc).abs() < 1e-12, "crease() writes the same layer as attr()");
    assert!((vd - 8.0).abs() < 1e-9, "every edge fully creased keeps the cube: {vd}");
    let e = err("b = box(1,1,1) | crease(\"top_rim\", 1.5)");
    assert!(e.contains("0..1"), "{e}");
}

#[test]
fn bevel_limit_weight_and_vgroup() {
    let (s, _) = run(
        "plain = box(2, 2, 2) | bevel(\"top_rim\", 0.2)\n\
         half = box(2, 2, 2) | bevel_weight(\"top_rim\", 0.5) | bevel(\"all\", 0.4, limit=\"weight\")\n\
         grp = box(2, 2, 2) | vgroup(\"g\", sel=\"z>0.9\") | bevel(\"all\", 0.2, limit=\"vgroup\", vgroup=\"g\")",
    );
    let v0 = part(&s, "plain").signed_volume();
    // Width 0.4 x weight 0.5 = 0.2 on the top rim only: the same solid as the plain bevel.
    assert!((part(&s, "half").signed_volume() - v0).abs() < 1e-9);
    assert_eq!(part(&s, "half").faces.len(), part(&s, "plain").faces.len());
    // Both ends of only the top rim edges weigh 1 in the group.
    assert!((part(&s, "grp").signed_volume() - v0).abs() < 1e-9);
    // Different weights: each edge at its own width, in one call (the rims share no vertex, so
    // it is the two bevels one after the other).
    let (s, _) = run(
        "mixed = box(2,2,2) | bevel_weight(\"top_rim\", 0.5) | bevel_weight(\"bottom_rim\", 1) | bevel(\"all\", 0.2, limit=\"weight\")\n\
         two = box(2,2,2) | bevel(\"top_rim\", 0.1) | bevel(\"bottom_rim\", 0.2)",
    );
    assert!((part(&s, "mixed").signed_volume() - part(&s, "two").signed_volume()).abs() < 1e-9);
    assert_eq!(part(&s, "mixed").faces.len(), part(&s, "two").faces.len());
    let e = err("b = box(2,2,2) | bevel(\"all\", 0.2, limit=\"weight\")");
    assert!(e.contains("bevel_weight"), "{e}");
}

#[test]
fn mask_keeps_the_faces_of_the_group() {
    let (s, text) = run(
        "b = box(2, 2, 2) | subdivide(1) | vgroup(\"g\", sel=\"z>-0.1\")\n\
         m = b | mask(\"g\")\n\
         i = b | mask(\"g\", invert=true)\n\
         t = m | thicken(0.05)",
    );
    let m = part(&s, "m");
    assert!(m.surface, "an opened solid becomes a surface: {text}");
    // z > -0.1 holds z = 0 and z = 1 rows: the top (4 quads) and the upper half of the 4 sides.
    assert_eq!(m.faces.len(), 4 + 4 * 2);
    assert!(m.verts.iter().all(|p| p.z > -0.1));
    let i = part(&s, "i");
    assert_eq!(i.faces.len(), 4, "inverted: only faces with every vertex outside (the bottom quads at z = -1)");
    assert!(w(m, "g").iter().all(|&x| x == 1.0), "the group is carried onto the kept vertices");
    assert!(!part(&s, "t").surface);
}

#[test]
fn vertex_weight_modifiers() {
    let (s, _) = run(
        "b = box(2, 2, 2) | subdivide(1) | vgroup(\"a\", expr=\"0.5*z + 0.5\") | vgroup(\"b\", 0.25)\n\
         e = b | vweight_edit(\"a\", falloff_type=\"sharp\")\n\
         e2 = b | vweight_edit(\"a\", remove=true, remove_threshold=0.6)\n\
         e3 = e2 | vweight_edit(\"a\", default_weight=0.8, add=true, add_threshold=0.5)\n\
         mx = b | vweight_mix(\"a\", \"b\", mix_mode=\"add\")\n\
         mn = b | vweight_mix(\"a\", \"b\", mix_mode=\"mul\", mix_set=\"and\")\n\
         pr = b | vgroup(\"p\", 1) | vweight_proximity(\"p\", target=(0, 0, 3), mode=\"object\", min=2, max=4)\n\
         pg = b | vgroup(\"q\", 1) | vweight_proximity(\"q\", target=box(1, 1, 1, at=(0, 0, 2)), mode=\"geometry\", proximity=[\"face\"], min=0, max=2)",
    );
    let b = part(&s, "b");
    let a = w(b, "a");
    for (i, p) in b.verts.iter().enumerate() {
        let x = a[i];
        assert!((w(part(&s, "e"), "a")[i] - x * x).abs() < 1e-6, "sharp falloff");
        let e2 = w(part(&s, "e2"), "a")[i];
        assert!((e2 - if x < 0.6 { 0.0 } else { x }).abs() < 1e-6, "remove below threshold");
        let e3 = w(part(&s, "e3"), "a")[i];
        assert!((e3 - if x <= 0.6 { 0.8 } else { x }).abs() < 1e-6, "removed members come back at default_weight");
        assert!((w(part(&s, "mx"), "a")[i] - (x + 0.25).fmin(1.0)).abs() < 1e-6, "mix add");
        let want = if x > 0.0 { x * 0.25 } else { 0.0 };
        assert!((w(part(&s, "mn"), "a")[i] - want).abs() < 1e-6, "mix mul on and-set");
        // Object mode: one distance between the origins (0 -> (0,0,3) = 3) for every vertex.
        assert!((w(part(&s, "pr"), "p")[i] - 0.5).abs() < 1e-6, "object distance");
        let _ = p;
        // Geometry distance to the box from z = 1.5 to 2.5 (|x|, |y| <= 0.5).
        let dx = (p.x.abs() - 0.5).fmax(0.0);
        let dy = (p.y.abs() - 0.5).fmax(0.0);
        let dz = (1.5 - p.z).fmax(0.0);
        let gd = (dx * dx + dy * dy + dz * dz).sqrt();
        assert!((w(part(&s, "pg"), "q")[i] - (gd / 2.0).clamp(0.0, 1.0)).abs() < 1e-6, "geometry distance v{i}");
    }
}

/// Blender 5.1's defaults (handover\\hard\\r5\\bl_vw_defaults.py): Vertex Weight Mix works on the
/// vertices in both groups (Mix Set "and"); Vertex Weight Proximity measures Object Distance, and
/// in Geometry Distance the target's vertices only.
#[test]
fn vertex_weight_defaults_match_blender() {
    let (s, _) = run(
        "b = box(2, 2, 2) | subdivide(1) | vgroup(\"a\", expr=\"0.5*z + 0.5\") | vgroup(\"h\", 0.5, sel=\"z>0.5\")\n\
         mx = b | vweight_mix(\"a\", \"h\", mix_mode=\"set\")\n\
         po = b | vgroup(\"p\", 1) | vweight_proximity(\"p\", target=box(1, 1, 1, at=(0, 0, 2)))\n\
         pg = b | vgroup(\"p\", 1) | vweight_proximity(\"p\", target=box(1, 1, 1, at=(0, 0, 2)), mode=\"geometry\")",
    );
    let b = part(&s, "b");
    for (i, p) in b.verts.iter().enumerate() {
        // Blender: members of both groups take h's 0.5, the others keep a.
        let want = if p.z > 0.5 { 0.5 } else { 0.5 * p.z + 0.5 };
        assert!((w(part(&s, "mx"), "a")[i] - want).abs() < 1e-6, "mix set on the and-set v{i}");
        // Object Distance: origin (0,0,0) to the target's (0,0,2) = 2, past max 1: weight 1 everywhere.
        assert!((w(part(&s, "po"), "p")[i] - 1.0).abs() < 1e-6, "object distance v{i}");
        // Geometry Distance to the nearest target vertex (corners (+-0.5, +-0.5, 1.5 | 2.5)).
        let d = ((p.x.abs() - 0.5).powi(2) + (p.y.abs() - 0.5).powi(2) + (p.z - 1.5).powi(2)).sqrt();
        assert!((w(part(&s, "pg"), "p")[i] - d.fmin(1.0)).abs() < 1e-6, "vertex distance v{i}");
    }
}

#[test]
fn data_transfer_copies_groups_colours_and_uvs() {
    let (s, text) = run(
        "src = box(2, 2, 2) | subdivide(2) | vgroup(\"g\", expr=\"0.5*z + 0.5\") | attr(\"tint\", (1, 0.5, 0, 1), domain=\"corner\") | unwrap()\n\
         dst = box(2, 2, 2) | subdivide(1) | data_transfer(src, data=[\"vgroups\", \"colors\", \"uvs\"], mapping=\"nearest_face_interpolated\")\n\
         top = box(2, 2, 2) | subdivide(2) | data_transfer(src, mapping=\"topology\")",
    );
    assert!(text.contains("data_transfer: g, tint"), "{text}");
    let d = part(&s, "dst");
    let g = w(d, "g");
    for (i, p) in d.verts.iter().enumerate() {
        assert!((g[i] - (0.5 * p.z + 0.5)).abs() < 1e-6);
    }
    let tint = at::layer(d, "tint").unwrap();
    assert_eq!(tint.domain, at::Domain::Corner);
    assert!(tint.data.chunks(4).all(|c| c.iter().zip([1.0f32, 0.5, 0.0, 1.0]).all(|(a, b)| (a - b).abs() < 1e-5)));
    assert!(d.faces.iter().all(|f| f.uvs.len() == f.verts.len()), "every face got UVs");
    let e = err("a = box(1,1,1) | vgroup(\"g\") \nb = box(1,1,1) | subdivide(1) | data_transfer(a, mapping=\"topology\")");
    assert!(e.contains("same number"), "{e}");
    let (t, sm) = (part(&s, "top"), part(&s, "src"));
    assert_eq!(w(t, "g"), w(sm, "g"), "topology mapping copies by index");
}

#[test]
fn membership_matches_blender() {
    // Weight-0 members are in the group: vg:a selects them, vweight_edit(add=) leaves them alone,
    // vweight_mix(mix_set="a") processes them; non-members get the defaults.
    let (s, _) = run(
        "b = grid(2, 2, nx=4) | vgroup(\"a\", 0, sel=\"in_box((-5,-5,-5),(0.1,5,5))\")\n\
         t = b | transform(verts=\"vg:a\", move=(0, 0, 1))\n\
         e = b | vweight_edit(\"a\", default_weight=0.4, add=true, add_threshold=0)\n\
         m = b | vgroup(\"h\", 0.5) | vweight_mix(\"a\", \"h\", mix_mode=\"add\", mix_set=\"a\", default_a=0.2)\n\
         p = b | vweight_proximity(\"a\", target=(0, 0, 3), mode=\"object\", min=2, max=4)",
    );
    let b = part(&s, "b");
    let t = part(&s, "t");
    for (i, q) in b.verts.iter().enumerate() {
        let member = q.x < 0.1;
        assert_eq!(t.verts[i].z - q.z, if member { 1.0 } else { 0.0 }, "vg:a selects weight-0 members, v{i}");
        assert!((w(part(&s, "e"), "a")[i] - if member { 0.0 } else { 0.4 }).abs() < 1e-6, "edit add v{i}");
        assert!((w(part(&s, "m"), "a")[i] - if member { 0.5 } else { 0.0 }).abs() < 1e-6, "mix set a");
        assert!((w(part(&s, "p"), "a")[i] - if member { 0.5 } else { 0.0 }).abs() < 1e-6, "proximity members only");
    }
}

#[test]
fn solidify_and_decimate_take_a_vertex_group() {
    let (s, _) = run(
        "g = grid(2, 2, nx=4) | vgroup(\"g\", expr=\"0.5*x + 0.5\")\n\
         a = g | solidify(0.3, vgroup=\"g\", vgroup_factor=0.25)\n\
         b = g | solidify(0.3, vgroup=\"g\", invert_vgroup=true)\n\
         c = g | solidify(0.3)\n\
         s = sphere(1, segments=32, rings=16) | vgroup(\"k\", expr=\"clamp(0.5 - z, 0, 1)\")\n\
         d = s | decimate(0.3, vgroup=\"k\")\n\
         e = s | decimate(0.3)",
    );
    let g = part(&s, "g");
    let depth = |m: &PolyMesh, x: f64, y: f64| m.verts.iter().filter(|q| (q.x - x).abs() < 1e-9 && (q.y - y).abs() < 1e-9).map(|q| q.z).fold(0.0f64, f64::fmin);
    for p in &g.verts {
        let w = 0.5 * p.x + 0.5;
        assert!((depth(part(&s, "a"), p.x, p.y) + 0.3 * (0.25 + 0.75 * w)).abs() < 1e-6, "factor rule at {p:?}");
        assert!((depth(part(&s, "b"), p.x, p.y) + 0.3 * (1.0 - w)).abs() < 1e-6, "inverted, factor 0 at {p:?}");
        assert!((depth(part(&s, "c"), p.x, p.y) + 0.3).abs() < 1e-9, "no group: full thickness");
    }
    let sp = part(&s, "s");
    let top: Vec<_> = sp.verts.iter().filter(|p| p.z >= 0.5).collect();
    // Decimate returns single-precision positions, as Blender.
    let kept = |m: &PolyMesh| top.iter().filter(|p| m.verts.iter().any(|q| (***p - *q).len() < 1e-6)).count();
    assert_eq!(kept(part(&s, "d")), top.len(), "weight-0 vertices never collapse");
    assert!(kept(part(&s, "e")) < top.len() / 2);
    assert!(part(&s, "d").faces.len() < sp.faces.len());
    let e = err("s = sphere(1) | vgroup(\"k\") | decimate(mode=\"planar\", vgroup=\"k\")");
    assert!(e.contains("belongs to mode=\"collapse\""), "{e}");
    let e = err("g = grid(2, 2) | solidify(0.3, vgroup_factor=0.5)");
    assert!(e.contains("need vgroup="), "{e}");
}

#[test]
fn data_transfer_mappings_mix_and_normals() {
    let (s, text) = run(
        "a = grid(2, 2, nx=4) | vgroup(\"g\", 0.8)\n\
         b = grid(2, 2, nx=4) | vgroup(\"g\", 0.2)\n\
         add = b | data_transfer(a, vert_mapping=\"topology\", mix_mode=\"add\", mix_factor=0.5)\n\
         sub = b | data_transfer(a, vert_mapping=\"polyinterp_nearest\", mix_mode=\"sub\", mix_factor=1)\n\
         thr = b | data_transfer(a, mix_mode=\"below_threshold\", mix_factor=0.1)\n\
         up = sphere(1, segments=16, rings=8) | smooth() | point_normals(to=(0, 0, 100))\n\
         ball = icosphere(1.02, subdivs=2) | smooth() | data_transfer(up, data=[\"normals\"], loop_mapping=\"polyinterp_lnorproj\")\n\
         far = icosphere(3, subdivs=1) | data_transfer(a, max_distance=0.5)",
    );
    let wv = |n: &str| w(part(&s, n), "g");
    assert!(wv("add").iter().all(|x| (x - (0.5 * 1.0 + 0.5 * 0.2)).abs() < 1e-6), "add: factor x (dst + src) + (1 - factor) x dst");
    assert!(wv("sub").iter().all(|x| x.abs() < 1e-6), "sub clamps 0.2 - 0.8 to 0");
    assert!(wv("thr").iter().all(|x| (x - 0.2).abs() < 1e-6), "below_threshold 0.1 leaves 0.2 alone");
    let ball = part(&s, "ball");
    let n = ball.compute_corner_normals();
    assert!(n.iter().flatten().all(|v| v.z > 0.99), "transferred custom normals point up");
    let plain = marmor_core::primitives::make_icosphere(1.02, 2, 1);
    assert_eq!(ball.verts.len(), plain.verts.len());
    assert!(text.contains("without a source"), "{text}");
    let e = err("a = grid(2,2) | vgroup(\"g\")\nb = grid(2,2) | data_transfer(a, mix_mode=\"blend\")");
    assert!(e.contains("unknown mix_mode"), "{e}");
    let e = err("a = grid(2,2) | vgroup(\"g\")\nb = grid(2,2) | data_transfer(a, vert_mapping=\"closest\")");
    assert!(e.contains("unknown vert_mapping"), "{e}");
}
