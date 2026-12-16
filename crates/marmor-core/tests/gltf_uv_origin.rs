//! glTF puts the UV origin at the top left (V down); Marmor's UVs start at the bottom left (as in
//! Blender and OBJ). The `.glb` writers flip V for every `TEXCOORD_n`; `.obj` `vt` stays as is.
use marmor_core::export::{write_glb_bytes, write_scene_glb_bytes};
use marmor_core::primitives::make_box;
use marmor_core::PolyMesh;
use std::sync::Arc;

/// One glTF vertex: (position, normal, TEXCOORD_0, TEXCOORD_1?).
type GltfVertex = ([f32; 3], [f32; 3], [f32; 2], Option<[f32; 2]>);

/// Every vertex of every primitive in a `.glb`.
fn read_vertices(glb: &[u8]) -> Vec<GltfVertex> {
    let json_len = u32::from_le_bytes(glb[12..16].try_into().expect("test fixture is valid")) as usize;
    let json: serde_json::Value = serde_json::from_slice(&glb[20..20 + json_len]).expect("test fixture is valid");
    let bin = &glb[20 + json_len + 8..];
    let read = |acc: usize, n: usize| -> Vec<Vec<f32>> {
        let a = &json["accessors"][acc];
        let bv = &json["bufferViews"][a["bufferView"].as_u64().expect("test fixture has the expected element") as usize];
        let off = bv["byteOffset"].as_u64().unwrap_or(0) as usize + a["byteOffset"].as_u64().unwrap_or(0) as usize;
        (0..a["count"].as_u64().expect("test fixture has the expected element") as usize)
            .map(|i| (0..n).map(|k| f32::from_le_bytes(bin[off + (i * n + k) * 4..off + (i * n + k) * 4 + 4].try_into().expect("test fixture is valid"))).collect())
            .collect()
    };
    let mut out = Vec::new();
    for mesh in json["meshes"].as_array().expect("test fixture has the expected element") {
        for prim in mesh["primitives"].as_array().expect("test fixture has the expected element") {
            let at = &prim["attributes"];
            let pos = read(at["POSITION"].as_u64().expect("test fixture has the expected element") as usize, 3);
            let nrm = read(at["NORMAL"].as_u64().expect("test fixture has the expected element") as usize, 3);
            let uv = read(at["TEXCOORD_0"].as_u64().expect("test fixture has the expected element") as usize, 2);
            let uv1 = at.get("TEXCOORD_1").and_then(|v| v.as_u64()).map(|a| read(a as usize, 2));
            for i in 0..pos.len() {
                out.push((
                    [pos[i][0], pos[i][1], pos[i][2]],
                    [nrm[i][0], nrm[i][1], nrm[i][2]],
                    [uv[i][0], uv[i][1]],
                    uv1.as_ref().map(|u| [u[i][0], u[i][1]]),
                ));
            }
        }
    }
    out
}

/// A 2-unit box whose top face carries a cube-projection style map: uv = (x/2 + 0.5, y/2 + 0.5).
fn mapped_box() -> PolyMesh {
    let mut m = make_box(2.0, 2.0, 2.0, 0);
    for fi in 0..m.faces.len() {
        let uvs: Vec<[f32; 2]> = m.faces[fi].verts.iter().map(|&v| [(m.verts[v].x / 2.0 + 0.5) as f32, (m.verts[v].y / 2.0 + 0.5) as f32]).collect();
        m.faces[fi].uvs = uvs;
    }
    m
}

fn top_corner_uv(verts: &[GltfVertex]) -> [f32; 2] {
    // World (1, 1, 1) on the top face is glTF Y-up (1, 1, -1) with normal +Y.
    let v = verts
        .iter()
        .find(|(p, n, _, _)| (p[0] - 1.0).abs() < 1e-5 && (p[1] - 1.0).abs() < 1e-5 && (p[2] + 1.0).abs() < 1e-5 && n[1] > 0.9)
        .expect("top corner");
    v.2
}

#[test]
fn glb_texcoords_use_the_gltf_top_left_origin() {
    // Marmor / Blender UV (1, 1) at the top face's (1, 1, 1) corner is glTF (1, 0).
    let m = mapped_box();
    let single = read_vertices(&write_glb_bytes(&m, true).unwrap());
    assert_eq!(top_corner_uv(&single), [1.0, 0.0]);
    let arc = Arc::new(m);
    let scene = read_vertices(&write_scene_glb_bytes(&[("b", &arc, [0.0; 3])], true).unwrap());
    assert_eq!(top_corner_uv(&scene), [1.0, 0.0]);
    // Every vertex: glTF v = 1 - Marmor v (Marmor v = y/2 + 0.5 on this map, y = -glTF z).
    for (p, n, uv, _) in &single {
        if n[1] > 0.9 {
            let marmor_v = -p[2] / 2.0 + 0.5;
            assert!((uv[1] - (1.0 - marmor_v)).abs() < 1e-5, "{p:?} {uv:?}");
        }
    }
}

#[test]
fn obj_vt_keeps_the_bottom_left_origin() {
    let m = mapped_box();
    let obj = String::from_utf8(marmor_core::export::write_obj_bytes(&m).unwrap()).unwrap();
    // The (1, 1, 1) corner's vt is (1, 1) as stored.
    assert!(obj.lines().any(|l| l == "vt 1.000000 1.000000"), "{obj}");
}

#[test]
fn partial_uv_maps_export_missing_faces_at_the_origin_in_both_formats() {
    // QA m6: only the top face keeps its UVs. Both writers keep the map and put the other faces'
    // corners at (0, 0) (glTF (0, 1) after the V flip), as Blender gives faces with no source.
    let mut m = mapped_box();
    let top = (0..m.faces.len()).max_by(|&a, &b| m.face_normal(a).z.total_cmp(&m.face_normal(b).z)).expect("faces");
    for (fi, f) in m.faces.iter_mut().enumerate() {
        if fi != top {
            f.uvs.clear();
        }
    }
    let verts = read_vertices(&write_glb_bytes(&m, true).unwrap());
    assert_eq!(top_corner_uv(&verts), [1.0, 0.0]);
    for (p, n, uv, _) in &verts {
        assert!(uv[0].is_finite() && uv[1].is_finite(), "{p:?} {uv:?}");
        if n[1] < 0.9 {
            assert_eq!(*uv, [0.0, 1.0], "{p:?} {n:?}");
        }
    }
    let obj = String::from_utf8(marmor_core::export::write_obj_bytes(&m).unwrap()).unwrap();
    let vt: Vec<&str> = obj.lines().filter(|l| l.starts_with("vt ")).collect();
    assert_eq!(vt.len(), 24, "{obj}");
    // 20 corners of the five bare faces, plus the top face's own (-1, -1) corner at (0, 0).
    assert_eq!(vt.iter().filter(|l| **l == "vt 0.000000 0.000000").count(), 21, "{obj}");
    assert!(obj.lines().filter(|l| l.starts_with("f ")).all(|l| l.split_whitespace().skip(1).all(|c| c.contains('/'))), "{obj}");
}
