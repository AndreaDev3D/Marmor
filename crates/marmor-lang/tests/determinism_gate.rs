//! Reproducible builds: the same script gives the same scene every run, bit for bit (vertices,
//! faces, tags, op ids, marks, attributes, materials, UVs and the shading normals the exports write),
//! and the exported .obj/.glb/.stl/.3mf/.usdz bytes are equal across two processes.
//!
//! Every example of the language reference and the spec topics, plus one chain per op family, is
//! evaluated twice in this process, each time on a new thread. Two evaluations use different
//! `HashMap` seeds (std's `RandomState` keys are random per thread and change per map), so any
//! output that depends on hash iteration order shows up here. The cross-process test re-runs this
//! test binary as a child twice and compares the exported bytes.

use marmor_core::scene::Scene;
use marmor_lang::{eval_script, spec_topic, Dialect, SPEC_TOPICS};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

/// One chain per op family (booleans, knife/imprint, groove, bevel, inset, extrude, thicken,
/// subsurf, remesh modes, deformers, array/mirror, sweep/loft/tube, text, metaball, scatter,
/// sculpt, UV, random selection).
const CHAINS: &[(&str, &str)] = &[
    ("boolean", "p = box(2,2,1) | cut(cyl(0.3,2,segs=24), at=[(-0.5,0,0),(0.5,0,0)]) | add(sphere(0.5, segs=24), at=(0,0,0.5))"),
    ("boolean_flush", "p = box(1,1,1) | add(box(1,1,1), at=(1,0,0)) | add(box(1,1,1), at=(0,1,0))"),
    ("imprint", "p = sphere(1, segs=32) | imprint([(-0.4,-0.3),(0.4,-0.3),(0.4,0.3),(-0.4,0.3)], dir=\"top\", tag=\"pn\") | inset(\"tag:pn\", 0.05, depth=-0.02)"),
    ("imprint_box", "p = box(2,2,1) | imprint([(-0.5,-0.5),(0.5,-0.5),(0.5,0.5),(-0.5,0.5)], dir=\"top\", tag=\"a\") | extrude(\"tag:a\", 0.1)"),
    ("imprint_vertices", "p = cyl(1,1,segs=8) | imprint([(0,0),(1,0),(0,1)], dir=\"top\", tag=\"t\")"),
    ("imprint_hull", "p = sphere(1, segs=48) | scale(3,1,1) | imprint([(-0.85,0.1),(-0.15,0.1),(-0.15,0.6),(-0.85,0.6)], dir=\"top\", tag=\"p1\") | imprint([(0.15,0.1),(0.85,0.1),(0.85,0.6),(0.15,0.6)], dir=\"top\", tag=\"p2\")"),
    ("multires", "p = sphere(1, segs=16) | multires(2) | displace(0.05, \"marmor_noise\", scale=4)"),
    ("knife", "p = box(2,2,2) | knife(normal=(1,1,1), offset=0.2)"),
    ("groove", "p = sphere(1, segs=32) | scale(2,1,1) | groove([[(-1,-1.2),(-1,1.2)], [(0.5,-1.2),(0.5,1.2)], [(-2,0),(2,0)]], 0.02, 0.01, profile=\"square\")"),
    ("bevel", "p = box(1,1,1) | bevel(\"sharp\", 0.1, segs=2)"),
    ("bevel_cut", "p = cyl(1.2, 0.15, segs=48) | cut(cyl(0.05, 1, segs=16), at=[(0.9*cos(2*pi*i/6), 0.9*sin(2*pi*i/6), 0) for i in range(6)]) | bevel(\"sharp and z>0\", 0.02, segs=2)"),
    ("fillet", "p = box(1,1,1) | fillet(0.1)"),
    ("inset_extrude", "p = box(1,1,1) | inset(\"top\", 0.1) | extrude(\"top\", 0.2)"),
    // Two sunk panels on a UV'd hull: the inset's rebuilt rim band took its template face (and so
    // the face its UVs are read from) from a hash set.
    ("inset_two_panels_uv", "p = sphere(1) | scale(3,1,1) | imprint([(-0.8,0.1),(-0.2,0.1),(-0.2,0.6),(-0.8,0.6)], dir=\"top\", tag=\"p1\") | inset(\"tag:p1\", 0.05, depth=0.03) | imprint([(0.3,-0.7),(1.4,-0.7),(1.4,-0.2),(0.3,-0.2)], dir=\"top\", tag=\"p2\") | inset(\"tag:p2\", 0.04, depth=-0.03)"),
    ("inset_two_panels_bevel", "p = sphere(1) | scale(3,1,1) | imprint([(-0.8,0.1),(-0.2,0.1),(-0.2,0.6),(-0.8,0.6)], dir=\"top\", tag=\"p1\") | inset(\"tag:p1\", 0.05, depth=0.03) | imprint([(0.3,-0.7),(1.4,-0.7),(1.4,-0.2),(0.3,-0.2)], dir=\"top\", tag=\"p2\") | inset(\"tag:p2\", 0.04, depth=-0.03) | bevel(\"boundary(tag:p1_rim) or boundary(tag:p2_rim)\", 0.008, segs=2)"),
    ("thicken", "p = grid(2,2,8,8) | thicken(0.1)"),
    ("thicken_bent", "p = grid(2,2,nx=8) | deform(\"bend\", axis=x, angle=90) | thicken(0.2)"),
    ("solidify", "p = sphere(1, segs=16) | solidify(0.1)"),
    ("subsurf", "p = cyl(1,2,segs=16) | subsurf(2, limit_surface=true)"),
    ("subsurf_crease", "p = box(2,2,2) | crease(\"top_rim\", 0.5) | subsurf(2, limit_surface=true)"),
    ("remesh_voxel", "p = box(1,1,1) | add(sphere(0.6), at=(0.5,0,0.5)) | remesh(0.1)"),
    ("remesh_quad", "p = sphere(1, segs=24) | remesh(mode=\"quad\", faces=300)"),
    ("decimate", "p = sphere(1, segs=32) | decimate(0.3)"),
    ("twist", "p = box(0.5,0.5,3) | deform(\"twist\", axis=z, angle=90)"),
    ("bend", "p = box(0.4,0.4,4) | deform(\"bend\", \"y\", 90)"),
    ("array_mirror", "p = box(1,0.5,0.5) | array(4, (1.2,0,0)) | move(0.3,0,0) | mirror(x)"),
    ("tube", "p = tube([(0,0,0),(1,0,0.5),(2,1,1)], r=0.1)"),
    ("sweep", "p = sweep([(0.1,0),(0,0.1),(-0.1,0),(0,-0.1)], [(0,0,0),(1,0,1),(2,0,1)], twist=45)"),
    ("loft", "p = loft([(0,[(-1,-1),(1,-1),(1,1),(-1,1)]), (1,[(-0.5,-0.5),(0.5,-0.5),(0.5,0.5),(-0.5,0.5)])])"),
    ("revolve", "p = revolve([(0.5,0),(1,0),(1,1),(0.5,1)], segs=24)"),
    ("text", "p = text3d(\"Marmor 8\", 1, 0.2)"),
    ("metaball", "p = metaball([((0,0,0),1),((0.8,0,0),0.7)])"),
    ("scatter", "_g = grid(2,2,4,4)\np = scatter(_g, 20, seed=3) | inst(box(0.05,0.05,0.05))"),
    ("sculpt", "p = sphere(1) | sculpt([[(0.3,-0.4,0.85), (0.3,0.4,0.85)]], brush=\"clay_strips\", radius=0.2, symmetry=\"x\")"),
    ("unwrap", "p = box(1,2,0.5) | unwrap(angle=45, margin=0.01)"),
    ("smart_project", "p = cyl(1,1,segs=16) | smart_project(angle=66) | pack_islands(margin=0.01)"),
    ("uv_polar_options", "p = sphere(1) | uv_project(\"cube\", size=1) | seams_from_islands() | uv_project(\"sphere\", direction=\"equator\", align=\"zy\", seam=true, pole=\"fan\")"),
    ("shrinkwrap_blender", "b = sphere(1, segs=16)\ncap = sphere(1.3, segs=12) | delete(faces=\"z<0.3\") | scale(1.15, 0.85, 1)\ng = grid(2, 2, 6, 6) | translate(0.1, 0, 1.4)\nn = g | shrinkwrap(b, snap=\"above_surface\", offset=0.05)\nv = g | shrinkwrap(b, mode=\"nearest_vertex\")\np = g | shrinkwrap(b, mode=\"project\", negative=true, levels=1, limit=1, cull=\"front\", invert_cull=true, aux=cap)\nt = g | shrinkwrap(cap, mode=\"target_project\")"),
    ("armature_bbones", "r = grid(0.6, 6, 3, 30) | rotate(90, 0, 0) | thicken(0.4) | armature(bones=[(\"a\", (0,0,-3), (0,0,-1)), (\"b\", (0,0,-1), (0,0,1), \"a\", 20), (\"c\", (0,0,1), (0,0,3), \"b\")], weights=\"auto\") | bone(\"b\", segments=6, mapping=\"curved\", curve_in=(0.2, 0)) | pose_bone(\"c\", rot=(30, 0, 10)) | pose_bone(\"a\", loc=(0, 0.1, 0)) | pose(preserve_volume=true)"),
    ("laplacian_deform_blender", "c = cyl(0.6, 3, segs=12) | loop_cut((0.6, 0, 0), cuts=7)\nb = box(1, 1, 4) | subdivide(3)\nw = b | laplacian_deform([(\"z<-1.9\", (0, 0, 0)), (\"z>1.9\", (0, 0.4, -0.3), (40, 0, 20))], repeat=3)\nv = c | laplacian_deform([(\"z<-1.4\", (0, 0, 0)), (\"z>1.4\", (0.5, 0.2, 0), (0, 0, 45))], repeat=2)"),
    ("mesh_deform_blender", "c = box(3, 3, 3) | subdivide(1)\nw = box(2, 2, 2) | subdivide(2) | rot(10, 0, 20) | mesh_deform(c, c | transform(\"z>1.4\", move=(0, 0, 0.8)), precision=4)\nd = box(2, 2, 2) | subdivide(1) | mesh_deform(c, c | move(0.3, 0, 0), precision=3, dynamic=true)"),
    ("displace_wave_blender_tex", "d = sphere(1, segs=16, rings=8) | displace(0.2, \"marble\", noise_scale=0.4, turbulence=3, midlevel=0.3)\nw = grid(4, 4, nx=16) | wave(time=3, texture=\"clouds\", noise_scale=0.5)\nc = cyl(1, 2, segs=8) | weighted_normal() | displace(0.25, direction=\"custom_normal\")\nr = sphere(1, segs=16, rings=8) | displace(0.2, \"magic\", direction=\"rgb_xyz\", turbulence=3)"),
    ("uv_project_cameras", "p = sphere(1) | uv_project(projectors=[((0,0,3),(0,0,0),1.5), ((3,0.4,0.2),(80,5,95),\"persp\",50,(0.1,0)), ((0.2,0.1,0),(90,0,30),\"pano\",3,(0.05,0.1))], aspect=(2,1), scale=(1.2,0.9))"),
    ("uv_view_camera", "p = box(1,1,1) | uv_project(\"view\", camera=((0.3,-5,0.4),(85,0,5)), resolution=(800,600))"),
    ("uv_average_shear", "p = icosphere(1) | uv_project(\"cube\", size=1) | uv_warp(scale=(1.6,0.7), rotate=15) | average_island_scale(scale_uv=true, shear=true)"),
    ("uv_stretch_blend", "p = sphere(1) | uv_project(\"cylinder\") | minimize_stretch(3, blend=0.3, fill_holes=true)"),
    ("uv_pack_pins", "p = box(2,1,1) | uv_project(\"cube\", size=4) | uv_pin(\"top\") | pack_islands(pin=true, merge_overlap=true, udim_source=\"original_aabb\", rotate_method=\"axis_aligned_y\")"),
    ("uv_unwrap_weights", "p = box(2,1,1) | vgroup(\"w\", weight=1, sel=\"top\") | unwrap(method=\"minimum_stretch\", weights=\"w\", weight_factor=2)"),
    ("uv_tools_islands", "p = icosphere(1, subdivs=2) | smart_project(66, margin=0.03) | align_rotation(\"auto\") | uv_randomize(seed=3, loc=(0.2,0.1), rot=30, scale=(0.5,1.5)) | arrange_islands(axis=\"x\", align=\"center\", order=\"small_to_large\") | uv_transform(rotate=10, mirror=\"x\") | uv_overlap()"),
    ("uv_tools_corners", "p = icosphere(1) | uv_project(\"cube\", size=1) | uvs_rotate(ccw=true) | uvs_reverse(faces=\"z>0.5\") | uv_merge(0.05, shared_vertex=true) | uv_align(\"y\", position=\"max\", faces=\"z>0.2\") | uv_weld(faces=\"z>0.8\") | uv_snap(pixels=(64,64)) | copy_mirrored_faces() | uv_stitch(faces=\"z>0\")"),
    ("uv_tools_pinned_unwrap", "p = cyl(1,2,segs=16) | uv_project(\"cube\", size=1) | seams_from_islands() | uv_pin(verts=\"nearest((1,0,1)) or nearest((0.924,0.383,-1))\") | unwrap(method=\"conformal\", margin=0) | uv_map(\"b\") | uv_reset() | uv_map_remove(\"b\")"),
    ("uv_blender_defaults", "p = cyl(1,2,segs=16) | uv_project(\"cylinder\") | uv_project(\"cube\", faces=\"top\") | seam(\"top_rim\") | unwrap(faces=\"top or bottom\") | pack_islands() | minimize_stretch() | smart_project() | lightmap_pack(map=\"lm\") | mark_sharp(angle=30) | face_strength() | point_normals()"),
    ("shade_blender_defaults", "p = cyl(1, 1.6, segs=11) | bevel(\"top_rim\", 0.2, segs=3) | smooth() | smooth(by_angle=true) | smooth(50) | flat() | smooth()"),
    ("uv_stitch_rip", "p = grid(2, 2, 2) | seam(\"all\") | unwrap(rotate_method=\"any\") | uv_transform(rotate=37, faces=\"x>0 and y>0\") | uv_stitch(midpoint=true, faces=\"x<0.5\") | uv_stitch(mode=\"edge\") | uv_rip(\"x>0 and y>0\", offset=(0.2, 0.1))"),
    ("normals_tools_blender", "p = box(1,1,1) | bevel(\"all\", 0.2, segs=2) | displace(0.03, \"random\", seed=2) | average_normals(mode=\"face_area\", weight=70) | set_normals_from_faces(\"top\") | normals_tools(\"add\", vector=(0.2,0.3,0.9)) | normals_tools(\"multiply\", vector=(1,0.5,2)) | smooth_normals(0.7) | rotate_normals(30, axis=(1,1,0)) | flip_normals() | normals_tools(\"reset\")"),
    ("uv_smart_rotate","p = cyl(1,1,segs=16) | smart_project(rotate_method=\"axis_aligned_x\", margin_method=\"add\", margin=0.02)"),
    ("random_select", "p = sphere(1, segs=16) | extrude(\"random(0.3, seed=5)\", 0.1)"),
    ("spin", "p = grid(1,1) | spin(angle=180, steps=6, axis=\"y\", center=(2,0,0))"),
    ("bridge", "p = bridge(circle(1, segs=12), circle(0.6, segs=12, z=1))"),
    ("offset_round", "p = box(1,0.6,0.4) | offset(0.1)"),
    ("offset_miter", "p = cyl(0.5, 0.3, segs=6) | offset(0.1, join=\"miter\")"),
    ("offset_chamfer", "p = box(1,0.6,0.4) | offset(0.1, join=\"chamfer\", segments=3)"),
    ("offset_concave", "p = box(1,1,0.4) | cut(box(0.4,0.4,1), at=(0.3,0.3,0)) | offset(0.08)"),
    ("multires_levels", "p = box(1,1,1) | multires(2) | multires_level(1) | move(0,0,0.1) | multires_level(2)"),
    ("sculpt_dyntopo", "p = sphere(1) | sculpt([(0,0,1),(0.5,0,0.8)], brush=\"draw\", radius=0.4, strength=0.5, dyntopo=0.05)"),
    ("sculpt_multires", "p = box(1,1,1) | multires(2) | sculpt([(0,0,0.6),(0.2,0,0.6)], brush=\"inflate\", radius=0.4)"),
    ("sdf_blend", "p = sdf(sphere(0.5)) | sdf_union(box(0.8,0.8,0.8) | move(0.4,0,0), blend=0.2) | to_mesh(voxel=0.04, threshold=0, adaptivity=0.5)"),
    ("quad_remesh_sym", "p = box(2,2,1) | add(cyl(0.4,1), at=(0,0,0.5)) | remesh(mode=\"quad\", faces=600, preserve_sharp=true, symmetry=\"x\")"),
    ("dual_mesh", "p = sphere(1, segs=16) | dual_mesh()"),
    // QA r4 M6: three panels (sunk, raised, extruded) with bevelled rims on a UV'd hull.
    ("hull_3panels_mixed", "h = sphere(1, segs=48) | scale(3,1,1) | imprint([(-0.8,0.1),(-0.2,0.1),(-0.2,0.6),(-0.8,0.6)], dir=\"top\", tag=\"p1\") | inset(\"tag:p1\", 0.04, depth=-0.02) | imprint([(0.3,-0.7),(1.4,-0.7),(1.4,-0.2),(0.3,-0.2)], dir=\"top\", tag=\"p2\") | inset(\"tag:p2\", 0.04, depth=0.02) | imprint([(-2.0,-0.3),(-1.2,-0.3),(-1.2,0.3),(-2.0,0.3)], dir=\"top\", tag=\"p3\") | extrude(\"tag:p3\", 0.03) | bevel(\"boundary(tag:p1_rim) or boundary(tag:p2_rim)\", 0.006, segs=2) | bevel(\"boundary(tag:p3_cap)\", 0.006, segs=2)"),
    // QA r4 B3: grooves crossing next to a panel leave two faces sharing a two-edge path through
    // a vertex only they use; their triangulations must not cut the same diagonal.
    // QA r4 M5: hardened normals of panel rims bevelled next to grooves differed between runs
    // (the .obj's normal count 4144..4168 on the 04:27 binary; same vertices).
    ("hull_panel_grooves_bevel", "h = sphere(1, segs=48) | scale(3,1,1) | groove([[(-2,-1.2),(-2,1.2)], [(0,-1.2),(0,1.2)], [(2,-1.2),(2,1.2)]], 0.02, 0.01, profile=\"square\") | imprint([(-0.8,0.1),(-0.2,0.1),(-0.2,0.6),(-0.8,0.6)], dir=\"top\", tag=\"p1\") | inset(\"tag:p1\", 0.03, depth=-0.015) | imprint([(0.3,-0.7),(1.4,-0.7),(1.4,-0.2),(0.3,-0.2)], dir=\"top\", tag=\"p2\") | inset(\"tag:p2\", 0.03, depth=0.015) | bevel(\"boundary(tag:p1_inner) or boundary(tag:p2_inner)\", 0.004, segs=2)"),
    ("hull_grooves_panels","h = sphere(1, segs=48) | scale(3,1,1) | groove([[(-2,-1.2),(-2,1.2)], [(-1,-1.2),(-1,1.2)], [(0,-1.2),(0,1.2)], [(1,-1.2),(1,1.2)], [(2,-1.2),(2,1.2)], [(-2.6,0),(2.6,0)]], 0.02, 0.01, profile=\"square\") | imprint([(-0.85,0.1),(-0.15,0.1),(-0.15,0.6),(-0.85,0.6)], dir=\"top\", tag=\"p1\") | inset(\"tag:p1\", 0.05, depth=-0.02) | imprint([(0.15,0.1),(0.85,0.1),(0.85,0.6),(0.15,0.6)], dir=\"top\", tag=\"p2\") | extrude(\"tag:p2\", 0.02) | bevel(\"boundary(tag:inner)\", 0.005, segs=2, angle=0) | bevel(\"boundary(tag:cap)\", 0.005, segs=2)"),
];

fn hash_str(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// Per part: hashes of what a build produces (vertices bit for bit, faces with tags, materials and
/// UVs, marks, attributes, materials, flags, and the corner normals the exports write), plus the
/// report text. Internal bookkeeping (op ids, lineage ids) is left out. Each evaluation runs on a
/// fresh thread, as a new process would (thread-local caches start empty).
fn fingerprint(src: &str) -> Result<Vec<(String, u64)>, String> {
    let src = src.to_string();
    std::thread::spawn(move || fingerprint_here(&src)).join().map_err(|_| "panicked".to_string())?
}

fn fingerprint_here(src: &str) -> Result<Vec<(String, u64)>, String> {
    let mut s = Scene::new();
    let obs = eval_script(&mut s, Dialect::Pipe, src)?;
    let mut out = Vec::new();
    for name in s.part_names() {
        let m = s.get_part(&name).map_err(|e| format!("{e:?}"))?;
        let verts: Vec<[u64; 3]> = m.verts.iter().map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]).collect();
        let faces: Vec<String> = m.faces.iter().map(|f| format!("{:?}{:?}{}{:?}", f.verts, f.tags, f.mat_id, f.uvs)).collect();
        let normals = m.compute_corner_normals();
        let rest = format!(
            "{:?}\n{:?}\n{:?}\n{:?}{:?}{}{}\n{normals:?}",
            m.marks, m.attrs, m.materials, m.smooth_angle_deg, m.surface, m.weighted_normals, m.multires.is_some()
        );
        let mut h = DefaultHasher::new();
        verts.hash(&mut h);
        faces.hash(&mut h);
        rest.hash(&mut h);
        out.push((name, h.finish()));
    }
    let report = format!("{:?}\n{}\n{:?}\n{}", obs.parts, obs.diff, obs.warnings, obs.text.lines().skip(1).collect::<Vec<_>>().join("\n"));
    out.push(("<report>".into(), hash_str(&report)));
    Ok(out)
}

fn doc_examples() -> Vec<(String, String)> {
    let mut out = Vec::new();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/reference/language-and-formats.md");
    let text = std::fs::read_to_string(path).expect("test fixture is valid");
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let fence = lines[i].trim_end();
        if fence == "```text" || fence == "```marmor" {
            let start = i + 1;
            let mut end = start;
            while end < lines.len() && lines[end].trim_end() != "```" {
                end += 1;
            }
            let prev = lines[..i].iter().rev().find(|l| !l.trim().is_empty()).copied().unwrap_or("");
            if !prev.contains("<!-- fragment") {
                out.push((format!("language-and-formats.md:{}", i + 1), lines[start..end].join("\n")));
            }
            i = end + 1;
            continue;
        }
        i += 1;
    }
    for t in SPEC_TOPICS {
        let text = spec_topic(t).expect("test fixture is valid");
        for (k, span) in text.split('`').enumerate() {
            if k % 2 == 0 {
                continue;
            }
            let Some((lhs, rhs)) = span.split_once(" = ") else { continue };
            if !lhs.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || lhs.is_empty() || rhs.trim().is_empty() {
                continue;
            }
            out.push((format!("topic {t}"), span.to_string()));
        }
    }
    out
}

fn all_cases() -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = CHAINS.iter().map(|(n, s)| (format!("chain {n}"), s.to_string())).collect();
    v.extend(doc_examples());
    v
}

/// Ops known to differ between runs, each routed to the agent working on its file; a case using
/// one is skipped (and listed) until the fix lands. Remove an entry as soon as its op is fixed.
const KNOWN_NONDETERMINISTIC: &[(&str, &str)] = &[];

fn known(src: &str) -> Option<&'static str> {
    KNOWN_NONDETERMINISTIC.iter().find(|(m, _)| src.contains(m)).map(|(_, why)| *why)
}

#[test]
fn every_example_and_op_family_is_the_same_twice_in_one_process() {
    let mut differing = Vec::new();
    let mut ran = 0;
    for (name, src) in all_cases() {
        if let Some(why) = known(&src) {
            println!("skipped (known, {why}): {name}");
            continue;
        }
        let Ok(a) = fingerprint(&src) else { continue }; // fragments / examples that need files
        ran += 1;
        let b = fingerprint(&src).unwrap_or_default();
        if a != b {
            let parts: Vec<&str> = a.iter().zip(b.iter()).filter(|(x, y)| x != y).map(|(x, _)| x.0.as_str()).collect();
            differing.push(format!("{name}: parts {parts:?}: `{}`", src.replace('\n', "; ")));
        }
    }
    assert!(ran >= 60, "only {ran} cases ran");
    assert!(differing.is_empty(), "{} of {ran} cases differ between two runs:\n{}", differing.len(), differing.join("\n"));
}

const CHILD_ENV: &str = "MARMOR_DETERMINISM_CHILD_DIR";

/// Child mode: write the exports of every chain into the directory named by the environment.
#[test]
fn determinism_child_writes_exports() {
    let Ok(dir) = std::env::var(CHILD_ENV) else { return };
    let dir = std::path::PathBuf::from(dir);
    for (name, src) in CHAINS {
        if known(src).is_some() {
            continue;
        }
        let mut s = Scene::new();
        if eval_script(&mut s, Dialect::Pipe, src).is_err() {
            continue;
        }
        for part in s.part_names() {
            let m = s.get_part(&part).unwrap();
            for ext in ["obj", "glb", "stl", "3mf", "usdz"] {
                if let Ok(bytes) = marmor_core::export::export_mesh_bytes(m, ext) {
                    std::fs::write(dir.join(format!("{name}_{part}.{ext}")), bytes).unwrap();
                }
            }
        }
    }
}

#[test]
fn exports_are_byte_identical_across_processes() {
    if std::env::var(CHILD_ENV).is_ok() {
        return;
    }
    let exe = std::env::current_exe().unwrap();
    let base = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("det_gate_{}", std::process::id()));
    // The other test may sit in a module, when several files are built as one program.
    let child = module_path!().split_once("::").map_or("determinism_child_writes_exports".to_string(), |(_, m)| format!("{m}::determinism_child_writes_exports"));
    let mut dirs = Vec::new();
    for run in 0..2 {
        let d = base.join(format!("run{run}"));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let st = std::process::Command::new(&exe)
            .args([child.as_str(), "--exact", "--test-threads=1"])
            .env(CHILD_ENV, &d)
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(st.success(), "child run failed");
        dirs.push(d);
    }
    let mut names: Vec<_> = std::fs::read_dir(&dirs[0]).unwrap().map(|e| e.unwrap().file_name()).collect();
    names.sort();
    assert!(names.len() >= 4 * 20, "only {} export files written", names.len());
    let differing: Vec<String> = names
        .iter()
        .filter(|n| std::fs::read(dirs[0].join(n)).ok() != std::fs::read(dirs[1].join(n)).ok())
        .map(|n| n.to_string_lossy().into_owned())
        .collect();
    let _ = std::fs::remove_dir_all(&base);
    assert!(differing.is_empty(), "exports differ between two processes: {differing:?}");
}

/// The export triangulation of every valid solid in every case is a closed triangle mesh: each
/// directed edge once and its reverse once, no triangle twice (QA r4 B3).
#[test]
fn every_case_exports_a_closed_triangle_mesh() {
    let mut bad = Vec::new();
    let mut checked = 0;
    for (name, src) in all_cases() {
        let mut s = Scene::new();
        if eval_script(&mut s, Dialect::Pipe, &src).is_err() {
            continue;
        }
        for part in s.part_names() {
            let m = s.get_part(&part).unwrap();
            if m.surface || !marmor_core::invariants::MeshInvariants::compute(m).is_valid_solid() {
                continue;
            }
            checked += 1;
            let tris = match m.export_triangles() {
                Ok(t) => t,
                Err(e) => {
                    bad.push(format!("{name} / {part}: {e}"));
                    continue;
                }
            };
            let mut dir: Vec<(usize, usize)> = Vec::new();
            let mut keys: Vec<[usize; 3]> = Vec::new();
            for (fi, t) in tris.iter().enumerate() {
                let fv = &m.faces[fi].verts;
                for tri in t {
                    let g = tri.map(|k| fv[k]);
                    for k in 0..3 {
                        dir.push((g[k], g[(k + 1) % 3]));
                    }
                    let mut key = g;
                    key.sort_unstable();
                    keys.push(key);
                }
            }
            dir.sort_unstable();
            keys.sort_unstable();
            let twice = dir.windows(2).any(|w| w[0] == w[1]) || keys.windows(2).any(|w| w[0] == w[1]);
            let open = dir.iter().any(|&(a, b)| dir.binary_search(&(b, a)).is_err());
            if twice || open {
                bad.push(format!("{name} / {part}: edge used twice {twice}, open edge {open}"));
            }
        }
    }
    assert!(checked >= 60, "only {checked} solids checked");
    assert!(bad.is_empty(), "{} solids export a broken triangle mesh:\n{}", bad.len(), bad.join("\n"));
}
