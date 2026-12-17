//! U3: several UV maps exported as TEXCOORD_n, UV layout export.

use marmor_core::fmath::Fmath;
use marmor_core::export::write_glb_bytes;
use marmor_core::marks;
use marmor_core::primitives::make_box;
use marmor_core::uv_layout;
use marmor_core::PolyMesh;

/// (JSON, BIN) chunks of a .glb.
fn glb_chunks(b: &[u8]) -> (serde_json::Value, Vec<u8>) {
    assert_eq!(&b[0..4], b"glTF");
    let jlen = u32::from_le_bytes(b[12..16].try_into().expect("test fixture is valid")) as usize;
    let json: serde_json::Value = serde_json::from_slice(&b[20..20 + jlen]).expect("test fixture is valid");
    let off = 20 + jlen;
    let blen = u32::from_le_bytes(b[off..off + 4].try_into().expect("test fixture is valid")) as usize;
    (json, b[off + 8..off + 8 + blen].to_vec())
}

fn vec2_accessor(json: &serde_json::Value, bin: &[u8], acc: usize) -> Vec<[f32; 2]> {
    let a = &json["accessors"][acc];
    let bv = &json["bufferViews"][a["bufferView"].as_u64().expect("test fixture has the expected element") as usize];
    let off = bv["byteOffset"].as_u64().expect("test fixture has the expected element") as usize;
    let n = a["count"].as_u64().expect("test fixture has the expected element") as usize;
    (0..n)
        .map(|i| {
            let p = off + i * 8;
            [f32::from_le_bytes(bin[p..p + 4].try_into().expect("test fixture is valid")), f32::from_le_bytes(bin[p + 4..p + 8].try_into().expect("test fixture is valid"))]
        })
        .collect()
}

fn unwrapped_box() -> PolyMesh {
    let mut m = make_box(1.0, 1.0, 1.0, 0);
    marmor_core::uv::unwrap_lscm(&mut m, 45.0, 0.01).expect("test fixture is valid");
    m
}

#[test]
fn second_uv_map_is_exported_as_texcoord_1() {
    let mut m = unwrapped_box();
    let single = write_glb_bytes(&m, true).unwrap();
    let (j1, _) = glb_chunks(&single);
    assert!(j1["meshes"][0]["primitives"][0]["attributes"].get("TEXCOORD_1").is_none());

    // Second map: a copy of the first, squeezed into the lower-left quarter.
    let (created, count, active) = marks::select_uv_map(&mut m, "Lightmap").unwrap();
    assert!(created && count == 2 && active == 1);
    for f in &mut m.faces {
        for uv in &mut f.uvs {
            uv[0] *= 0.5;
            uv[1] *= 0.5;
        }
    }
    assert_eq!(marks::uv_map_names(&m).0, vec!["UVMap".to_string(), "Lightmap".to_string()]);

    let bytes = write_glb_bytes(&m, true).unwrap();
    let (json, bin) = glb_chunks(&bytes);
    let attrs = &json["meshes"][0]["primitives"][0]["attributes"];
    let t0 = vec2_accessor(&json, &bin, attrs["TEXCOORD_0"].as_u64().unwrap() as usize);
    let t1 = vec2_accessor(&json, &bin, attrs["TEXCOORD_1"].as_u64().unwrap() as usize);
    // glTF stores v' = 1 - v (top-left origin): back to Marmor's bottom-left UVs.
    let back = |t: Vec<[f32; 2]>| t.into_iter().map(|u| [u[0], 1.0 - u[1]]).collect::<Vec<_>>();
    let (t0, t1) = (back(t0), back(t1));
    let npos = json["accessors"][attrs["POSITION"].as_u64().unwrap() as usize]["count"].as_u64().unwrap() as usize;
    assert_eq!(t0.len(), npos);
    assert_eq!(t1.len(), npos);
    // TEXCOORD_0 is the first map (full square), TEXCOORD_1 the squeezed one, vertex by vertex.
    let max0 = t0.iter().fold(0f32, |a, u| a.fmax(u[0]).fmax(u[1]));
    let max1 = t1.iter().fold(0f32, |a, u| a.fmax(u[0]).fmax(u[1]));
    assert!(max0 > 0.6 && max1 <= 0.5 + 1e-6, "max0 {max0} max1 {max1}");
    for (a, b) in t0.iter().zip(&t1) {
        assert!((a[0] * 0.5 - b[0]).abs() < 1e-6 && (a[1] * 0.5 - b[1]).abs() < 1e-6, "{a:?} {b:?}");
    }

    // Switching back keeps both maps; the active one does not change the export order.
    marks::select_uv_map(&mut m, "UVMap").unwrap();
    let (json2, bin2) = glb_chunks(&write_glb_bytes(&m, true).unwrap());
    let a2 = &json2["meshes"][0]["primitives"][0]["attributes"];
    let t1b = back(vec2_accessor(&json2, &bin2, a2["TEXCOORD_1"].as_u64().unwrap() as usize));
    let max1b = t1b.iter().fold(0f32, |a, u| a.fmax(u[0]).fmax(u[1]));
    assert!(max1b <= 0.5 + 1e-6);
}

#[test]
fn uv_layout_svg_and_png() {
    let m = unwrapped_box();
    let svg = uv_layout::layout_svg(&[("box", &m)], 512).unwrap();
    assert_eq!(svg.matches("<polygon").count(), 6);
    assert!(svg.contains("width=\"512\""));
    let png = uv_layout::layout_png(&[("box", &m)], 128).unwrap();
    assert_eq!(&png[1..4], b"PNG");
    // Coverage of the raster matches the UV area of the faces (alpha > 0 inside faces).
    let rgba = uv_layout::layout_rgba(&[("box", &m)], 256).unwrap();
    let covered = rgba.chunks(4).filter(|p| p[3] > 0).count() as f64 / (256.0 * 256.0);
    let uv_area: f64 = m
        .faces
        .iter()
        .map(|f| {
            let n = f.uvs.len();
            (0..n).map(|i| {
                let (a, b) = (f.uvs[i], f.uvs[(i + 1) % n]);
                a[0] as f64 * b[1] as f64 - b[0] as f64 * a[1] as f64
            }).sum::<f64>().abs() * 0.5
        })
        .sum();
    assert!((covered - uv_area).abs() < 0.05, "covered {covered:.3} uv area {uv_area:.3}");
    let bare = make_box(1.0, 1.0, 1.0, 0);
    assert!(uv_layout::layout_svg(&[("b", &bare)], 64).unwrap_err().contains("no face has UVs"));
}
