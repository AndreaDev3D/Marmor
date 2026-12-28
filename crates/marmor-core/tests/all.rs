//! Every test file of this folder in one program: one link instead of over a hundred, minutes instead of an hour.
//! One file: `cargo test -p marmor-core --test all armature::` (its name with `::`).
//! A new file needs its two lines here; the test below names one that is missing.

mod uv_common; // shared by several files
#[path = "adversarial_soundness.rs"]
mod adversarial_soundness;
#[path = "armature.rs"]
mod armature;
#[path = "attributes.rs"]
mod attributes;
#[path = "bevel_curve_chains.rs"]
mod bevel_curve_chains;
#[path = "bevel_general.rs"]
mod bevel_general;
#[path = "bevel_weights.rs"]
mod bevel_weights;
#[path = "bezier_spline.rs"]
mod bezier_spline;
#[path = "blender_texture.rs"]
mod blender_texture;
#[path = "boolean_seams.rs"]
mod boolean_seams;
#[path = "boolean_warped_crossings.rs"]
mod boolean_warped_crossings;
#[path = "cage_deform.rs"]
mod cage_deform;
#[path = "cast.rs"]
mod cast;
#[path = "clearance_fit.rs"]
mod clearance_fit;
#[path = "color_shape.rs"]
mod color_shape;
#[path = "convex_hull.rs"]
mod convex_hull;
#[path = "curve_geom.rs"]
mod curve_geom;
#[path = "curve_wave_blender.rs"]
mod curve_wave_blender;
#[path = "data_transfer.rs"]
mod data_transfer;
#[path = "decimate_collapse.rs"]
mod decimate_collapse;
#[path = "decimate_disc_blender.rs"]
mod decimate_disc_blender;
#[path = "deform_keeps_faces.rs"]
mod deform_keeps_faces;
#[path = "deform_stretch.rs"]
mod deform_stretch;
#[path = "displace.rs"]
mod displace;
#[path = "dissolve.rs"]
mod dissolve;
#[path = "dualcon.rs"]
mod dualcon;
#[path = "dualcon_blender.rs"]
mod dualcon_blender;
#[path = "edit_transform.rs"]
mod edit_transform;
#[path = "edit_vertex_tools.rs"]
mod edit_vertex_tools;
#[path = "element_ops.rs"]
mod element_ops;
#[path = "exact_contact.rs"]
mod exact_contact;
#[path = "exact_contact_soundness.rs"]
mod exact_contact_soundness;
#[path = "extrude_modes.rs"]
mod extrude_modes;
#[path = "face_restore.rs"]
mod face_restore;
#[path = "feature_extraction.rs"]
mod feature_extraction;
#[path = "fillet.rs"]
mod fillet;
#[path = "fillet_post_boolean_sweep.rs"]
mod fillet_post_boolean_sweep;
#[path = "font_text.rs"]
mod font_text;
#[path = "fuzz_features.rs"]
mod fuzz_features;
#[path = "fuzz_invariants.rs"]
mod fuzz_invariants;
#[path = "gltf_uv_origin.rs"]
mod gltf_uv_origin;
#[path = "groove_panels.rs"]
mod groove_panels;
#[path = "icosphere.rs"]
mod icosphere;
#[path = "imprint_shading.rs"]
mod imprint_shading;
#[path = "inset_band_fairness.rs"]
mod inset_band_fairness;
#[path = "inset_hull_panels.rs"]
mod inset_hull_panels;
#[path = "inset_imprinted.rs"]
mod inset_imprinted;
#[path = "inset_region.rs"]
mod inset_region;
#[path = "issue_regressions.rs"]
mod issue_regressions;
#[path = "kernel_tests.rs"]
mod kernel_tests;
#[path = "knife.rs"]
mod knife;
#[path = "lattice_simple.rs"]
mod lattice_simple;
#[path = "loft_exact.rs"]
mod loft_exact;
#[path = "loop_tools.rs"]
mod loop_tools;
#[path = "mask_filter_blender.rs"]
mod mask_filter_blender;
#[path = "mcp_ergonomics.rs"]
mod mcp_ergonomics;
#[path = "mesh_curve.rs"]
mod mesh_curve;
#[path = "metaball.rs"]
mod metaball;
#[path = "modifiers_blender_match.rs"]
mod modifiers_blender_match;
#[path = "modifiers_generate.rs"]
mod modifiers_generate;
#[path = "modifiers_topology.rs"]
mod modifiers_topology;
#[path = "multires.rs"]
mod multires;
#[path = "needle_ears.rs"]
mod needle_ears;
#[path = "noise.rs"]
mod noise;
#[path = "normals_tools.rs"]
mod normals_tools;
#[path = "nurbs_modes.rs"]
mod nurbs_modes;
#[path = "nurbs_surface.rs"]
mod nurbs_surface;
#[path = "offset_exact.rs"]
mod offset_exact;
#[path = "path_ops.rs"]
mod path_ops;
#[path = "quad_remesh.rs"]
mod quad_remesh;
#[path = "reference_fit.rs"]
mod reference_fit;
#[path = "regression_fixes.rs"]
mod regression_fixes;
#[path = "revolve_angle.rs"]
mod revolve_angle;
#[path = "rig.rs"]
mod rig;
#[path = "row345_blender.rs"]
mod row345_blender;
#[path = "row345_g2_blender.rs"]
mod row345_g2_blender;
#[path = "scatter_sampling.rs"]
mod scatter_sampling;
#[path = "score_lines.rs"]
mod score_lines;
#[path = "sculpt.rs"]
mod sculpt;
#[path = "sculpt_boundary_blender.rs"]
mod sculpt_boundary_blender;
#[path = "sculpt_cloth_blender.rs"]
mod sculpt_cloth_blender;
#[path = "sculpt_expand_blender.rs"]
mod sculpt_expand_blender;
#[path = "sculpt_feather_blender.rs"]
mod sculpt_feather_blender;
#[path = "sculpt_older_blender.rs"]
mod sculpt_older_blender;
#[path = "sculpt_pose_blender.rs"]
mod sculpt_pose_blender;
#[path = "sculpt_pressure_blender.rs"]
mod sculpt_pressure_blender;
#[path = "sdf_volume.rs"]
mod sdf_volume;
#[path = "selection_blender.rs"]
mod selection_blender;
#[path = "selection_ext.rs"]
mod selection_ext;
#[path = "selection_options.rs"]
mod selection_options;
#[path = "selector_combinators.rs"]
mod selector_combinators;
#[path = "separate.rs"]
mod separate;
#[path = "shape_keys_rel.rs"]
mod shape_keys_rel;
#[path = "shrinkwrap.rs"]
mod shrinkwrap;
#[path = "smooth_filters.rs"]
mod smooth_filters;
#[path = "smooth_verts.rs"]
mod smooth_verts;
#[path = "solidify_complex.rs"]
mod solidify_complex;
#[path = "solidify_even_blender.rs"]
mod solidify_even_blender;
#[path = "solidify_hq_blender.rs"]
mod solidify_hq_blender;
#[path = "solidify_options.rs"]
mod solidify_options;
#[path = "subdivide_op.rs"]
mod subdivide_op;
#[path = "subsurf_shape_keys_blender.rs"]
mod subsurf_shape_keys_blender;
#[path = "surface.rs"]
mod surface;
#[path = "topo_edit.rs"]
mod topo_edit;
#[path = "triangulate_op.rs"]
mod triangulate_op;
#[path = "triangulation.rs"]
mod triangulation;
#[path = "tube_caps.rs"]
mod tube_caps;
#[path = "units_export.rs"]
mod units_export;
#[path = "uv_export.rs"]
mod uv_export;
#[path = "uv_projection.rs"]
mod uv_projection;
#[path = "uv_seams.rs"]
mod uv_seams;
#[path = "validity_gate.rs"]
mod validity_gate;
#[path = "vgroups.rs"]
mod vgroups;
#[path = "warp_wave.rs"]
mod warp_wave;
#[path = "weight_mods.rs"]
mod weight_mods;
#[path = "weld.rs"]
mod weld;
#[path = "writer_name.rs"]
mod writer_name;

#[test]
fn every_test_file_is_listed() {
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let list = std::fs::read_to_string(here.join("all.rs")).unwrap();
    let missing: Vec<String> = std::fs::read_dir(&here)
        .unwrap()
        .filter_map(|e| e.unwrap().file_name().into_string().ok())
        .filter(|f| f.ends_with(".rs") && f != "all.rs" && !list.contains(&format!("#[path = \"{f}\"]")))
        .collect();
    assert!(missing.is_empty(), "add these files to tests/all.rs, or they never run: {missing:?}");
}
