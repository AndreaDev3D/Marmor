use marmor_core::attributes::{set_bones, Bone};
use marmor_core::export::{
    indexed_triangles, match_polygons, match_triangles, relative_winding, write_glb_bytes, write_glb_bytes_with_map,
    write_scene_glb_bytes_with_map, GlbPrimitiveMap,
};
use marmor_core::instancing::{SceneExportNode, Trs};
use marmor_core::math::Vec3;
use marmor_core::{armature, shape_keys, vgroups, Material, PolyMesh, Unit};
use serde_json::Value;
use std::sync::Arc;

fn fixture() -> PolyMesh {
    let mut m = PolyMesh::new();
    m.surface = true;
    for (x, y) in [
        (0, 0),
        (2, 0),
        (2, 2),
        (0, 2),
        (-2, 0),
        (0, 0),
        (-2, -2),
        (0, -2),
        (3, 0),
        (5, 0),
        (5, 2),
        (4, 1),
        (3, 2),
        (7, 7),
    ] {
        m.add_vert(Vec3::new(x as f64, y as f64, 0.0));
    }
    // Interleave material groups, leave one empty and reverse the concave pentagon.
    m.materials = vec![Material::default(); 3];
    for points in [vec![0, 1, 2, 3], vec![12, 11, 10, 9, 8], vec![0, 3, 4], vec![5, 6, 7]] {
        let fi = m.add_face(points, 0, None);
        m.faces[fi].uvs = m.faces[fi]
            .verts
            .iter()
            .map(|&v| {
                let p = m.verts[v];
                [p.x as f32 * 0.5, p.y as f32 * 0.5]
            })
            .collect();
    }
    m.faces[1].mat_id = 2;
    m.faces[2].uvs[0] = [0.25, 0.0];
    m
}

fn chunks(glb: &[u8]) -> (Value, &[u8]) {
    assert_eq!(&glb[..4], b"glTF");
    let n = u32::from_le_bytes(glb[12..16].try_into().expect("chunk length")) as usize;
    (serde_json::from_slice(&glb[20..20 + n]).expect("JSON"), &glb[28 + n..])
}

fn view<'a>(json: &Value, bin: &'a [u8], accessor: &Value) -> &'a [u8] {
    let a = &json["accessors"][accessor.as_u64().expect("accessor") as usize];
    let v = &json["bufferViews"][a["bufferView"].as_u64().expect("view") as usize];
    let start = v["byteOffset"].as_u64().expect("offset") as usize;
    &bin[start..start + v["byteLength"].as_u64().expect("size") as usize]
}

fn float(bytes: &[u8], i: usize) -> f32 {
    f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().expect("float"))
}

fn check_draw(mesh: &PolyMesh, bytes: &[u8], maps: &[GlbPrimitiveMap]) {
    let (json, bin) = chunks(bytes);
    let prims = json["meshes"][0]["primitives"].as_array().expect("primitives");
    assert_eq!(maps.len(), prims.len());
    let tris = indexed_triangles(mesh).expect("triangles");
    for (p, map) in prims.iter().zip(maps) {
        let mat = p["material"].as_u64().expect("material") as u16;
        let attrs = &p["attributes"];
        let pos = view(&json, bin, &attrs["POSITION"]);
        let uv = view(&json, bin, &attrs["TEXCOORD_0"]);
        let indices = view(&json, bin, &p["indices"]);
        assert_eq!(pos.len(), 12 * map.points.len());
        assert_eq!(indices.len(), 2 * map.corners.len());
        let expected: Vec<_> = tris
            .iter()
            .filter(|t| mesh.faces[t.face].mat_id == mat)
            .flat_map(|t| t.corners.map(|c| (t.face, c)))
            .collect();
        assert_eq!(map.corners, expected);
        for (&(face, corner), idx) in map.corners.iter().zip(indices.chunks_exact(2)) {
            let row = u16::from_le_bytes(idx.try_into().expect("index")) as usize;
            let point = mesh.faces[face].verts[corner];
            assert_eq!(map.points[row], point);
            let v = mesh.verts[point] * 0.01;
            let [u, w] = mesh.faces[face].uvs[corner];
            assert_eq!([float(uv, 2 * row), float(uv, 2 * row + 1)], [u, 1.0 - w]);
            assert_eq!(
                [0, 1, 2].map(|i| float(pos, 3 * row + i)),
                [v.x as f32, v.z as f32, -v.y as f32]
            );
        }
    }
}

#[test]
fn draw_order_survives_seams_coincident_points_and_material_groups() {
    let m = fixture();
    let mapped = write_glb_bytes_with_map(&m, true, Unit::Centimeter).expect("export");
    assert_eq!(
        mapped,
        write_glb_bytes_with_map(&m, true, Unit::Centimeter).expect("repeat")
    );
    let (bytes, maps) = mapped;
    check_draw(&m, &bytes, &maps);
    assert_eq!(maps.len(), 2);
    let points = &maps[0].points;
    assert_eq!(points.iter().filter(|&&id| id == 0).count(), 2);
    assert_eq!(points.iter().filter(|&&id| id == 3).count(), 1);
    assert_eq!(points.iter().filter(|&&id| id == 5).count(), 1);
    assert!(maps.iter().all(|p| !p.points.contains(&13)));
    let default = write_glb_bytes(&m, true).expect("default");
    let (json, bin) = chunks(&default);
    let pos = &json["meshes"][0]["primitives"][0]["attributes"]["POSITION"];
    assert_eq!(view(&json, bin, pos).len() / 12 + 1, points.len());
}

#[test]
fn large_primitive_keeps_point_ids_across_the_u16_limit() {
    let mut mesh = PolyMesh::new();
    mesh.surface = true;
    for i in 0..21_846 {
        let p = Vec3::X * (2 * i) as f64;
        let a = mesh.add_vert(p);
        let b = mesh.add_vert(p + Vec3::X);
        let c = mesh.add_vert(p + Vec3::Y);
        mesh.add_face(vec![a, b, c], 0, None);
    }
    let (bytes, maps) = write_glb_bytes_with_map(&mesh, false, Unit::Meter).expect("large mesh");
    let (json, bin) = chunks(&bytes);
    let indices = view(&json, bin, &json["meshes"][0]["primitives"][0]["indices"]);
    assert_eq!(maps[0].points.len(), mesh.verts.len());
    assert_eq!(maps[0].corners.len(), mesh.verts.len());
    assert_eq!(indices.len(), mesh.verts.len() * 4);
    for (i, idx) in indices.chunks_exact(4).enumerate() {
        let row = u32::from_le_bytes(idx.try_into().expect("index")) as usize;
        let (face, corner) = maps[0].corners[i];
        assert_eq!(maps[0].points[row], mesh.faces[face].verts[corner]);
    }
}

#[test]
fn winding_and_matching_are_read_only() {
    let mesh = fixture();
    let src = indexed_triangles(&mesh).expect("triangles");
    assert_eq!(src.iter().map(|t| t.face).collect::<Vec<_>>(), [0, 0, 1, 1, 1, 2, 3]);
    for t in &src {
        let [a, b, c] = t.points.map(|i| mesh.verts[i]);
        assert_eq!((b - a).cross(c - a).z < 0.0, t.face == 1);
    }
    let mut draw: Vec<_> = src.iter().rev().map(|tri| tri.points).collect();
    for t in &mut draw {
        t.rotate_left(1);
    }
    draw[1].swap(1, 2);
    let matched = match_triangles(&src, &draw).expect("permutation");
    for (i, m) in matched.iter().enumerate() {
        let t = src[m.source];
        assert_eq!(m.source, src.len() - 1 - i);
        assert_eq!(m.reversed, i == 1);
        assert_eq!(m.corners.map(|c| mesh.faces[t.face].verts[c]), draw[i]);
    }
    assert_eq!(src, indexed_triangles(&mesh).expect("unchanged"));
    assert!(match_triangles(&src, &draw[1..]).is_err());
    draw[0] = draw[1];
    assert!(match_triangles(&src, &draw).is_err());
    draw[0] = [0, 1, usize::MAX];
    assert!(match_triangles(&src, &draw).is_err());
    let mut ambiguous = src.clone();
    ambiguous[0] = src[1];
    ambiguous[0].points.reverse();
    assert!(match_triangles(&ambiguous, &draw)
        .expect_err("duplicate")
        .contains("ambiguous"));
}

#[test]
fn skin_and_shape_rows_follow_the_source_point() {
    let mut m = fixture();
    let bone = |name: &str, head, tail, parent| Bone {
        name: name.into(),
        head,
        tail,
        parent,
        ext: Default::default(),
    };
    set_bones(
        &mut m,
        vec![
            bone("base", -Vec3::Z, Vec3::ZERO, None),
            bone("tip", Vec3::ZERO, Vec3::Z, Some(0)),
        ],
    );
    for name in ["base", "tip"] {
        let weights: Vec<_> = (0..m.verts.len())
            .map(|i| {
                let tip = if i == 5 { 0.75 } else { 0.25 };
                (i, if name == "tip" { tip } else { 1.0 - tip })
            })
            .collect();
        vgroups::assign(&mut m, name, &weights, vgroups::AssignMode::Replace).expect("weights");
    }
    let offsets: Vec<_> = (0..m.verts.len()).map(|i| Vec3::Z * i as f64).collect();
    shape_keys::set_shape_key(&mut m, "lift", &offsets).expect("key");
    let rotation = [("tip".into(), Vec3::new(0.0, 0.0, 15.0))];
    let before = armature::pose_with(&m, &rotation, false).expect("initial pose");
    let (bytes, maps) = write_glb_bytes_with_map(&m, true, Unit::Centimeter).expect("export");
    check_draw(&m, &bytes, &maps);
    let (json, bin) = chunks(&bytes);
    for (i, map) in maps.iter().enumerate() {
        let p = &json["meshes"][0]["primitives"][i];
        let joints = view(&json, bin, &p["attributes"]["JOINTS_0"]);
        let weights = view(&json, bin, &p["attributes"]["WEIGHTS_0"]);
        let deltas = view(&json, bin, &p["targets"][0]["POSITION"]);
        for (row, &point) in map.points.iter().enumerate() {
            assert_eq!(joints[8 * row], u8::from(point == 5));
            assert_eq!([0, 1, 2, 3].map(|k| float(weights, 4 * row + k)), [0.75, 0.25, 0., 0.]);
            assert_eq!(float(deltas, 3 * row + 1), (point as f64 * 0.01) as f32);
        }
    }
    let after = armature::pose_with(&m, &rotation, false).expect("repeat pose");
    assert_eq!(before.verts, after.verts);
    m.faces[0].verts.rotate_left(1);
    assert!(write_glb_bytes_with_map(&m, false, Unit::Meter).is_err());
}

#[test]
fn winding_plan_respects_open_boundaries_and_disconnected_pieces() {
    let mut mesh = fixture();
    mesh.faces[2].verts.reverse();
    mesh.faces[2].uvs.reverse();
    let before = serde_json::to_vec(&mesh).expect("input");
    assert_eq!(
        relative_winding(&mesh).expect("open surface"),
        [false, false, true, false]
    );
    assert_eq!(before, serde_json::to_vec(&mesh).expect("unchanged"));

    let mut cube = marmor_core::primitives::make_box(1., 1., 1., 1);
    cube.faces[1].verts.reverse();
    let mut expected = vec![false; cube.faces.len()];
    expected[1] = true;
    assert_eq!(relative_winding(&cube).expect("solid"), expected);
}

#[test]
fn winding_plan_rejects_bad_edges_vertices_and_cycles() {
    let mut mesh = fixture();
    mesh.add_face(vec![0, 3, 6], 0, None);
    assert!(relative_winding(&mesh)
        .expect_err("three faces on an edge")
        .contains("non-manifold"));
    let mut mesh = fixture();
    mesh.add_face(vec![3, 9, 13], 0, None);
    assert!(relative_winding(&mesh)
        .expect_err("split vertex fans")
        .contains("non-manifold"));
    let mut mesh = fixture();
    mesh.verts[4] = mesh.verts[0];
    assert!(relative_winding(&mesh)
        .expect_err("collapsed face")
        .contains("degenerate"));

    // A strip whose ends are identified with opposite orientations.
    let mut strip = PolyMesh::new();
    strip.surface = true;
    for i in 0..6 {
        strip.add_vert(Vec3::new((i % 3) as f64, (i / 3) as f64, 0.0));
    }
    for tri in [[0, 1, 4], [0, 4, 3], [1, 2, 5], [1, 5, 4], [2, 3, 0], [2, 0, 5]] {
        strip.add_face(tri.to_vec(), 0, None);
    }
    assert!(relative_winding(&strip)
        .expect_err("twisted strip")
        .contains("conflicting"));
}

#[test]
fn mapped_export_rejects_bad_uv_rows_but_accepts_empty_ones() {
    for row in [
        vec![[0.0, 0.0]; 3],
        vec![[0.0, 0.0]; 5],
        vec![[f32::NAN, 1.0]; 4],
        vec![[0.0, f32::INFINITY]; 4],
    ] {
        let mut mesh = fixture();
        mesh.faces[0].uvs.clone_from(&row);
        assert!(write_glb_bytes_with_map(&mesh, false, Unit::Meter)
            .expect_err("primary")
            .contains("UV"));
        assert!(write_glb_bytes(&mesh, false).is_ok());
        mesh.faces[0].uvs.clear();
        let mut extra = vec![vec![]; mesh.faces.len()];
        extra[0] = row;
        marmor_core::marks::set_second_uvs(&mut mesh, "extra", extra);
        assert!(write_glb_bytes_with_map(&mesh, false, Unit::Meter)
            .expect_err("secondary")
            .contains("UV"));
        mesh.marks.uv_maps[1].uvs[0].clear();
        assert!(write_glb_bytes_with_map(&mesh, false, Unit::Meter).is_ok());
    }
}

#[test]
fn mapped_export_checks_only_referenced_positions_in_metres() {
    let mut mesh = fixture();
    let huge = 2.0 * f32::MAX as f64;
    mesh.verts[13].x = huge;
    assert!(write_glb_bytes_with_map(&mesh, true, Unit::Meter).is_ok());
    mesh.verts[4].x = -huge;
    let err = write_glb_bytes_with_map(&mesh, true, Unit::Meter).expect_err("overflows f32");
    assert!(err.contains("point 4") && err.contains("f32"));
    let (bytes, maps) = write_glb_bytes_with_map(&mesh, true, Unit::Centimeter).expect("fits after scaling");
    check_draw(&mesh, &bytes, &maps);
}

#[test]
fn polygon_matches_keep_ring_order_and_reject_permuted_edges() {
    let mut mesh = fixture();
    let mut draw = vec![vec![10, 11, 12, 8, 9], vec![3, 0, 1, 2], vec![6, 7, 5], vec![4, 3, 0]];
    let matches = match_polygons(&mesh, &draw).expect("permuted faces");
    for (i, m) in matches.iter().enumerate() {
        assert_eq!(m.source, [1, 0, 3, 2][i]);
        assert_eq!(m.reversed, i == 0 || i == 3);
        let face = &mesh.faces[m.source];
        assert_eq!(m.corners.iter().map(|&c| face.verts[c]).collect::<Vec<_>>(), draw[i]);
    }
    assert!(match_polygons(&mesh, &draw[1..]).is_err());
    draw[0].swap(1, 2);
    assert!(match_polygons(&mesh, &draw).is_err());
    draw[0] = draw[1].clone();
    assert!(match_polygons(&mesh, &draw).is_err());
    draw[0].clear();
    assert!(match_polygons(&mesh, &draw).is_err());
    mesh.faces[1].verts = vec![0, 3, 2, 1].into();
    assert!(match_polygons(&mesh, &draw)
        .expect_err("ambiguous")
        .contains("ambiguous"));
}

#[test]
fn mapped_scene_shares_only_the_same_source_and_keeps_node_transforms() {
    let mut mesh = fixture();
    mesh.materials[2].name = "second".into();
    let shared = Arc::new(mesh.clone());
    let identical = Arc::new(mesh.clone());
    // Two coincident points exchange IDs without changing any packed attributes.
    mesh.faces[0].verts[0] = 5;
    mesh.faces[2].verts[0] = 5;
    mesh.faces[3].verts[0] = 0;
    let renumbered = Arc::new(mesh);
    let empty = Arc::new(PolyMesh::new());
    let placed = Trs {
        translation: [100., 200., 300.],
        rotation: [0., 0., 1., 0.],
        scale: [2., 3., 4.],
    };
    let nodes = [
        SceneExportNode {
            name: "empty",
            group: None,
            mesh: &empty,
            trs: Trs::IDENTITY,
        },
        SceneExportNode {
            name: "base",
            group: Some("parts/one"),
            mesh: &shared,
            trs: Trs::IDENTITY,
        },
        SceneExportNode {
            name: "new_ids",
            group: None,
            mesh: &renumbered,
            trs: Trs::IDENTITY,
        },
        SceneExportNode {
            name: "placed",
            group: Some("parts/two"),
            mesh: &shared,
            trs: placed,
        },
        SceneExportNode {
            name: "copy",
            group: None,
            mesh: &identical,
            trs: Trs::IDENTITY,
        },
    ];
    let (bytes, maps) = write_scene_glb_bytes_with_map(&nodes, true, Unit::Centimeter).expect("scene");
    let (doc, bin) = chunks(&bytes);
    assert_eq!(doc["meshes"].as_array().expect("meshes").len(), 3);
    assert_eq!(maps.len(), 3);
    assert_eq!(maps[0].nodes.iter().map(|n| n.0).collect::<Vec<_>>(), [1, 3]);
    assert_ne!(maps[0].primitives, maps[1].primitives);
    assert_eq!(maps[0].primitives, maps[2].primitives);
    let mut covered = Vec::new();
    for (id, map) in maps.iter().enumerate() {
        for &(src, dst) in &map.nodes {
            covered.push(src);
            let node = &doc["nodes"][dst];
            assert_eq!(node["mesh"], id);
            assert_eq!(node["name"], nodes[src].name);
            if src == 3 {
                assert_eq!(node["translation"], serde_json::json!([1.0, 3.0, -2.0]));
                assert_eq!(node["scale"], serde_json::json!([2.0, 4.0, 3.0]));
                assert_eq!(node["rotation"][1].as_f64().expect("Y rotation").abs(), 1.);
            }
        }
        let src = nodes[map.nodes[0].0].mesh;
        let (single, expected) = write_glb_bytes_with_map(src, true, Unit::Centimeter).expect("one mesh");
        let (local, local_bin) = chunks(&single);
        assert_eq!(map.primitives, expected);
        let primitives = doc["meshes"][id]["primitives"].as_array().expect("primitives");
        assert_eq!(primitives.len(), 2);
        for (i, p) in primitives.iter().enumerate() {
            let q = &local["meshes"][0]["primitives"][i];
            assert_eq!(view(&doc, bin, &p["indices"]), view(&local, local_bin, &q["indices"]));
            for name in ["POSITION", "NORMAL", "TEXCOORD_0"] {
                assert_eq!(
                    view(&doc, bin, &p["attributes"][name]),
                    view(&local, local_bin, &q["attributes"][name])
                );
            }
        }
    }
    covered.sort_unstable();
    assert_eq!(covered, [1, 2, 3, 4]);
}

#[test]
fn mapped_scene_rejects_bad_transforms_and_invalid_uv_rows() {
    let mut mesh = Arc::new(fixture());
    for trs in [
        Trs {
            translation: [f64::INFINITY, 0., 0.],
            ..Trs::IDENTITY
        },
        Trs {
            rotation: [0.; 4],
            ..Trs::IDENTITY
        },
    ] {
        let n = SceneExportNode {
            name: "part",
            group: None,
            mesh: &mesh,
            trs,
        };
        assert!(write_scene_glb_bytes_with_map(&[n], false, Unit::Meter).is_err());
    }
    Arc::make_mut(&mut mesh).faces[0].uvs.pop();
    let n = SceneExportNode {
        name: "part",
        group: None,
        mesh: &mesh,
        trs: Trs::IDENTITY,
    };
    assert!(write_scene_glb_bytes_with_map(&[n], false, Unit::Meter).is_err());
}

#[test]
fn malformed_faces_return_errors() {
    for points in [vec![0, 1], vec![0, 1, 0], vec![0, 1, usize::MAX]] {
        let mut mesh = fixture();
        mesh.add_face(points, 0, None);
        assert!(indexed_triangles(&mesh).is_err());
        assert!(write_glb_bytes_with_map(&mesh, false, Unit::Meter).is_err());
    }
}
