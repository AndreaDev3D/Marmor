//! Every test file of this folder in one program: one link instead of over a hundred, minutes instead of an hour.
//! One file: `cargo test -p marmor-lang --test all agent_habits_lang::` (its name with `::`).
//! A new file needs its two lines here; the test below names one that is missing.

#[path = "agent_habits_lang.rs"]
mod agent_habits_lang;
#[path = "animal_lang.rs"]
mod animal_lang;
#[path = "animation_lang.rs"]
mod animation_lang;
#[path = "ao_alone_lang.rs"]
mod ao_alone_lang;
#[path = "ao_poses_lang.rs"]
mod ao_poses_lang;
#[path = "armature_blender.rs"]
mod armature_blender;
#[path = "armature_lang.rs"]
mod armature_lang;
#[path = "attributes_lang.rs"]
mod attributes_lang;
#[path = "audit_regressions.rs"]
mod audit_regressions;
#[path = "bevel_angle_default_lang.rs"]
mod bevel_angle_default_lang;
#[path = "bevel_blender_quads_lang.rs"]
mod bevel_blender_quads_lang;
#[path = "bevel_custom_profile_lang.rs"]
mod bevel_custom_profile_lang;
#[path = "bevel_cutoff_lang.rs"]
mod bevel_cutoff_lang;
#[path = "bevel_debris_lang.rs"]
mod bevel_debris_lang;
#[path = "bevel_determinism_lang.rs"]
mod bevel_determinism_lang;
#[path = "bevel_gap_lang.rs"]
mod bevel_gap_lang;
#[path = "bevel_lang.rs"]
mod bevel_lang;
#[path = "bevel_limit_lang.rs"]
mod bevel_limit_lang;
#[path = "bevel_loop_slide_lang.rs"]
mod bevel_loop_slide_lang;
#[path = "bevel_options_lang.rs"]
mod bevel_options_lang;
#[path = "bevel_profiles_lang.rs"]
mod bevel_profiles_lang;
#[path = "bevel_qa_blockers.rs"]
mod bevel_qa_blockers;
#[path = "bevel_shading_lang.rs"]
mod bevel_shading_lang;
#[path = "bevel_slanted_end_lang.rs"]
mod bevel_slanted_end_lang;
#[path = "bevel_uv_blender.rs"]
mod bevel_uv_blender;
#[path = "bevel_vmesh_lang.rs"]
mod bevel_vmesh_lang;
#[path = "bisect_polygons_lang.rs"]
mod bisect_polygons_lang;
#[path = "blender_defaults_lang.rs"]
mod blender_defaults_lang;
#[path = "blender_defaults_proc_lang.rs"]
mod blender_defaults_proc_lang;
#[path = "blender_options_lang.rs"]
mod blender_options_lang;
#[path = "build_array_lang.rs"]
mod build_array_lang;
#[path = "cage_deform_lang.rs"]
mod cage_deform_lang;
#[path = "cards_lang.rs"]
mod cards_lang;
#[path = "cast_lang.rs"]
mod cast_lang;
#[path = "color_shape_lang.rs"]
mod color_shape_lang;
#[path = "compact_pipe_primitives.rs"]
mod compact_pipe_primitives;
#[path = "convex_hull_lang.rs"]
mod convex_hull_lang;
#[path = "corrective_smooth_lang.rs"]
mod corrective_smooth_lang;
#[path = "curve_geom_lang.rs"]
mod curve_geom_lang;
#[path = "curve_uvs_lang.rs"]
mod curve_uvs_lang;
#[path = "curves_blender_geom_lang.rs"]
mod curves_blender_geom_lang;
#[path = "cut_face_layout_lang.rs"]
mod cut_face_layout_lang;
#[path = "decimate_options_lang.rs"]
mod decimate_options_lang;
#[path = "deform_options_lang.rs"]
mod deform_options_lang;
#[path = "deform_positional_lang.rs"]
mod deform_positional_lang;
#[path = "deform_stretch_lang.rs"]
mod deform_stretch_lang;
#[path = "detail_flood_fill_lang.rs"]
mod detail_flood_fill_lang;
#[path = "determinism_gate.rs"]
mod determinism_gate;
#[path = "displace_lang.rs"]
mod displace_lang;
#[path = "displace_wave_blender.rs"]
mod displace_wave_blender;
#[path = "dissolve_lang.rs"]
mod dissolve_lang;
#[path = "edge_contact_lang.rs"]
mod edge_contact_lang;
#[path = "edge_ring_blender.rs"]
mod edge_ring_blender;
#[path = "edit_mode_round.rs"]
mod edit_mode_round;
#[path = "edit_open_surfaces_lang.rs"]
mod edit_open_surfaces_lang;
#[path = "edit_vertex_tools_lang.rs"]
mod edit_vertex_tools_lang;
#[path = "ergonomics_scent.rs"]
mod ergonomics_scent;
#[path = "export_colours_lang.rs"]
mod export_colours_lang;
#[path = "extrude_inset_lang.rs"]
mod extrude_inset_lang;
#[path = "face_restore_lang.rs"]
mod face_restore_lang;
#[path = "feathers_lang.rs"]
mod feathers_lang;
#[path = "fields_lang.rs"]
mod fields_lang;
#[path = "fillet_seam_lang.rs"]
mod fillet_seam_lang;
#[path = "fillet_tee_sweep_lang.rs"]
mod fillet_tee_sweep_lang;
#[path = "floating_parts_lang.rs"]
mod floating_parts_lang;
#[path = "flush_shared_surface_lang.rs"]
mod flush_shared_surface_lang;
#[path = "folded_boolean_lang.rs"]
mod folded_boolean_lang;
#[path = "formula_lang.rs"]
mod formula_lang;
#[path = "fuzz_expressiveness.rs"]
mod fuzz_expressiveness;
#[path = "gltf_files_lang.rs"]
mod gltf_files_lang;
#[path = "grammar_coverage.rs"]
mod grammar_coverage;
#[path = "groove_lang.rs"]
mod groove_lang;
#[path = "hardening_lang.rs"]
mod hardening_lang;
#[path = "hook_modifier_lang.rs"]
mod hook_modifier_lang;
#[path = "hull_panels_lang.rs"]
mod hull_panels_lang;
#[path = "icosphere_lang.rs"]
mod icosphere_lang;
#[path = "import_vertex_order.rs"]
mod import_vertex_order;
#[path = "imprint_line_ends_lang.rs"]
mod imprint_line_ends_lang;
#[path = "imprint_shared_run_lang.rs"]
mod imprint_shared_run_lang;
#[path = "imprint_snap_lang.rs"]
mod imprint_snap_lang;
#[path = "inset_panel_lang.rs"]
mod inset_panel_lang;
#[path = "knife_lang.rs"]
mod knife_lang;
#[path = "lang_expressiveness.rs"]
mod lang_expressiveness;
#[path = "laplacian_blender.rs"]
mod laplacian_blender;
#[path = "lattice_lang.rs"]
mod lattice_lang;
#[path = "lattice_strength_lang.rs"]
mod lattice_strength_lang;
#[path = "lint_critique.rs"]
mod lint_critique;
#[path = "lint_instances_lang.rs"]
mod lint_instances_lang;
#[path = "load_keeps_lang.rs"]
mod load_keeps_lang;
#[path = "load_rig_lang.rs"]
mod load_rig_lang;
#[path = "loft_default_lang.rs"]
mod loft_default_lang;
#[path = "loft_exact_lang.rs"]
mod loft_exact_lang;
#[path = "loop_tools_lang.rs"]
mod loop_tools_lang;
#[path = "marks_carry_lang.rs"]
mod marks_carry_lang;
#[path = "marks_note_lang.rs"]
mod marks_note_lang;
#[path = "mask_filter_lang.rs"]
mod mask_filter_lang;
#[path = "mask_smooth_lang.rs"]
mod mask_smooth_lang;
#[path = "material_textures.rs"]
mod material_textures;
#[path = "measure_pairs_lang.rs"]
mod measure_pairs_lang;
#[path = "mesh_curve_lang.rs"]
mod mesh_curve_lang;
#[path = "mesh_deform_blender.rs"]
mod mesh_deform_blender;
#[path = "meshops_lang.rs"]
mod meshops_lang;
#[path = "metaball_lang.rs"]
mod metaball_lang;
#[path = "modifier_options_lang.rs"]
mod modifier_options_lang;
#[path = "modifiers_lang.rs"]
mod modifiers_lang;
#[path = "modifiers_topology_lang.rs"]
mod modifiers_topology_lang;
#[path = "multires_lang.rs"]
mod multires_lang;
#[path = "near_parallel_boolean_lang.rs"]
mod near_parallel_boolean_lang;
#[path = "noise_lang.rs"]
mod noise_lang;
#[path = "normals_tools_lang.rs"]
mod normals_tools_lang;
#[path = "nurbs_lang.rs"]
mod nurbs_lang;
#[path = "nurbs_surface_lang.rs"]
mod nurbs_surface_lang;
#[path = "own_uvs_lang.rs"]
mod own_uvs_lang;
#[path = "painting_lang.rs"]
mod painting_lang;
#[path = "part_lists_lang.rs"]
mod part_lists_lang;
#[path = "part_origin_lang.rs"]
mod part_origin_lang;
#[path = "path_lang.rs"]
mod path_lang;
#[path = "qa_r4_topo.rs"]
mod qa_r4_topo;
#[path = "quad_field_lang.rs"]
mod quad_field_lang;
#[path = "quad_options_lang.rs"]
mod quad_options_lang;
#[path = "quad_remesh_lang.rs"]
mod quad_remesh_lang;
#[path = "remesh_octree_lang.rs"]
mod remesh_octree_lang;
#[path = "reported_fixes_lang.rs"]
mod reported_fixes_lang;
#[path = "revolve_angle_lang.rs"]
mod revolve_angle_lang;
#[path = "rig_lang.rs"]
mod rig_lang;
#[path = "rigged_asset_lang.rs"]
mod rigged_asset_lang;
#[path = "round5_fixes.rs"]
mod round5_fixes;
#[path = "row345_g2_lang.rs"]
mod row345_g2_lang;
#[path = "row345_lang.rs"]
mod row345_lang;
#[path = "scatter_lang.rs"]
mod scatter_lang;
#[path = "score_lang.rs"]
mod score_lang;
#[path = "screw_uv_lang.rs"]
mod screw_uv_lang;
#[path = "sculpt_expand_lang.rs"]
mod sculpt_expand_lang;
#[path = "sculpt_lang.rs"]
mod sculpt_lang;
#[path = "sculpt_layers_lang.rs"]
mod sculpt_layers_lang;
#[path = "sdf_lang.rs"]
mod sdf_lang;
#[path = "selection_ext_lang.rs"]
mod selection_ext_lang;
#[path = "selector_lang.rs"]
mod selector_lang;
#[path = "self_crossing_primitives_lang.rs"]
mod self_crossing_primitives_lang;
#[path = "shading_defaults.rs"]
mod shading_defaults;
#[path = "shading_through_booleans_lang.rs"]
mod shading_through_booleans_lang;
#[path = "shape_keys_blender.rs"]
mod shape_keys_blender;
#[path = "shape_keys_lang.rs"]
mod shape_keys_lang;
#[path = "sheet_orientation.rs"]
mod sheet_orientation;
#[path = "sheets_lang.rs"]
mod sheets_lang;
#[path = "shrinkwrap_blender.rs"]
mod shrinkwrap_blender;
#[path = "shrinkwrap_lang.rs"]
mod shrinkwrap_lang;
#[path = "smooth_verts_lang.rs"]
mod smooth_verts_lang;
#[path = "smooth_warp_lang.rs"]
mod smooth_warp_lang;
#[path = "smoother_vgroup_blender.rs"]
mod smoother_vgroup_blender;
#[path = "solidify_complex_lang.rs"]
mod solidify_complex_lang;
#[path = "solidify_options_lang.rs"]
mod solidify_options_lang;
#[path = "spline_lang.rs"]
mod spline_lang;
#[path = "subdivide_lang.rs"]
mod subdivide_lang;
#[path = "subsurf_quality_blender.rs"]
mod subsurf_quality_blender;
#[path = "subsurf_uv_smooth_lang.rs"]
mod subsurf_uv_smooth_lang;
#[path = "surface_deform_blender.rs"]
mod surface_deform_blender;
#[path = "surface_lang.rs"]
mod surface_lang;
#[path = "surface_trim.rs"]
mod surface_trim;
#[path = "text_blender_lang.rs"]
mod text_blender_lang;
#[path = "text_font_lang.rs"]
mod text_font_lang;
#[path = "topo_edit_lang.rs"]
mod topo_edit_lang;
#[path = "transform_lang.rs"]
mod transform_lang;
#[path = "triangulate_lang.rs"]
mod triangulate_lang;
#[path = "tube_caps_lang.rs"]
mod tube_caps_lang;
#[path = "union_pinched_seam_lang.rs"]
mod union_pinched_seam_lang;
#[path = "usd_lang.rs"]
mod usd_lang;
#[path = "uv_carry_gate.rs"]
mod uv_carry_gate;
#[path = "uv_defaults.rs"]
mod uv_defaults;
#[path = "uv_lang.rs"]
mod uv_lang;
#[path = "uv_lightmap_blender.rs"]
mod uv_lightmap_blender;
#[path = "uv_options.rs"]
mod uv_options;
#[path = "uv_pack_blender.rs"]
mod uv_pack_blender;
#[path = "uv_project_blender.rs"]
mod uv_project_blender;
#[path = "uv_rectify_lang.rs"]
mod uv_rectify_lang;
#[path = "uv_tools.rs"]
mod uv_tools;
#[path = "validation.rs"]
mod validation;
#[path = "vcolor_tools_lang.rs"]
mod vcolor_tools_lang;
#[path = "vgroup_lock_sort_lang.rs"]
mod vgroup_lock_sort_lang;
#[path = "vgroups_lang.rs"]
mod vgroups_lang;
#[path = "warp_blender_lang.rs"]
mod warp_blender_lang;
#[path = "warp_texture_lang.rs"]
mod warp_texture_lang;
#[path = "weight_mods_lang.rs"]
mod weight_mods_lang;
#[path = "weighted_normal_vgroup_lang.rs"]
mod weighted_normal_vgroup_lang;
#[path = "weld_lang.rs"]
mod weld_lang;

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
