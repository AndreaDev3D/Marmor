//! Rotate / Reverse Colors and Convert Color Attribute (`vcolor_rotate`, `vcolor_reverse`,
//! `vcolor_convert`). Checked against Blender 5.1 on the same subdivided box (Blender run on
//! Marmor's mesh in Marmor's order): rotate, reverse and the float conversions agree within 1e-4
//! (Blender's own sRGB / linear round trip), byte averaging exactly; the rules are pinned here.

use marmor_core::fmath::Fmath;
use marmor_core::attributes::{self as at, Domain};
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> (Scene, String) {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("eval: {e}"));
    assert!(obs.ok, "{}", obs.text);
    (s, obs.text)
}

fn err(src: &str) -> String {
    let mut s = Scene::new();
    match eval_script(&mut s, Dialect::Pipe, src) {
        Ok(o) if o.ok => panic!("expected an error for {src}"),
        Ok(o) => o.text,
        Err(e) => e,
    }
}

const SRC: &str = "c = box(2, 2, 2) | subdivide(1) | vcolor(\"c\", expr=\"(index/96, 0.5 + 0.45*sin(3*index), 1 - index/96)\", domain=\"corner\")\n\
                   p = box(2, 2, 2) | subdivide(1) | vcolor(\"c\", expr=\"(0.5 + 0.5*x, 0.5 + 0.45*sin(3*index), 0.5 - 0.5*z)\")\n\
                   rot = c | vcolor_rotate()\n\
                   ccw = c | vcolor_rotate(ccw=true)\n\
                   rev_top = c | vcolor_reverse(\"top\")\n\
                   prot = p | vcolor_rotate()\n\
                   to_point = c | vcolor_convert(\"c\", domain=\"point\")\n\
                   to_point_byte = c | vcolor_convert(\"c\", domain=\"point\", type=\"byte\")\n\
                   to_corner = p | vcolor_convert(\"c\", domain=\"corner\")\n\
                   to_byte = p | vcolor_convert(\"c\", type=\"byte\")";

fn colors(s: &Scene, part: &str) -> (Domain, Vec<[f32; 4]>) {
    let m = s.get_part(part).expect("part");
    let l = at::layer(m, "c").expect("layer c");
    (l.domain, l.data.chunks(4).map(|c| [c[0], c[1], c[2], c[3]]).collect())
}

fn s2l(c: f32) -> f64 {
    let c = c as f64;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).fpowf(2.4) }
}

fn l2s(c: f64) -> f64 {
    if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.fpowf(1.0 / 2.4) - 0.055 }
}

#[test]
fn corner_colours_turn_inside_each_face_as_blender() {
    let (s, text) = run(SRC);
    let m = s.get_part("c").expect("c");
    let (_, c0) = colors(&s, "c");
    let (_, rot) = colors(&s, "rot");
    let (_, ccw) = colors(&s, "ccw");
    let (_, rev) = colors(&s, "rev_top");
    let mut start = 0;
    for f in &m.faces {
        let k = f.verts.len();
        let top = f.verts.iter().all(|&v| m.verts[v].z > 0.99);
        for i in 0..k {
            // Rotate: each corner takes the colour of the corner before it; ccw the one after.
            assert_eq!(rot[start + i], c0[start + (i + k - 1) % k]);
            assert_eq!(ccw[start + i], c0[start + (i + 1) % k]);
            assert_eq!(rev[start + i], if top { c0[start + k - 1 - i] } else { c0[start + i] });
        }
        start += k;
    }
    // Point colours do not turn (Blender's operators act on face-corner colours only).
    assert_eq!(colors(&s, "prot").1, colors(&s, "p").1);
    assert!(text.contains("nothing to turn"), "{text}");
}

#[test]
fn conversion_averages_like_blender() {
    let (s, _) = run(SRC);
    let m = s.get_part("c").expect("c");
    let (_, c0) = colors(&s, "c");
    let mut lin = vec![[0f64; 4]; m.verts.len()];
    let mut bytes = vec![[0u32; 4]; m.verts.len()];
    let mut n = vec![0u32; m.verts.len()];
    let mut ci = 0;
    for f in &m.faces {
        for &v in &f.verts {
            for k in 0..4 {
                lin[v][k] += if k < 3 { s2l(c0[ci][k]) } else { c0[ci][k] as f64 };
                bytes[v][k] += (c0[ci][k] * 255.0).round() as u32;
            }
            n[v] += 1;
            ci += 1;
        }
    }
    let (d, pt) = colors(&s, "to_point");
    let (_, pb) = colors(&s, "to_point_byte");
    assert_eq!(d, Domain::Point);
    for v in 0..m.verts.len() {
        for k in 0..4 {
            // Float colours: the corners' mean in linear light.
            let want = if k < 3 { l2s(lin[v][k] / n[v] as f64) } else { lin[v][k] / n[v] as f64 };
            assert!((pt[v][k] as f64 - want).abs() < 1e-5, "v{v}: {:?}", pt[v]);
            // Byte colours: the mean of the sRGB bytes, rounded down.
            assert_eq!((pb[v][k] * 255.0).round() as u32, bytes[v][k] / n[v], "v{v} byte");
        }
    }
    // Point to corner copies; 8-bit rounds each channel to the nearest 1/255.
    let (d, corner) = colors(&s, "to_corner");
    assert_eq!(d, Domain::Corner);
    let (_, p0) = colors(&s, "p");
    let mp = s.get_part("p").expect("p");
    let corners: Vec<usize> = mp.faces.iter().flat_map(|f| f.verts.iter().copied()).collect();
    for (ci, &v) in corners.iter().enumerate() {
        assert_eq!(corner[ci], p0[v]);
    }
    let (_, by) = colors(&s, "to_byte");
    for (a, b) in by.iter().zip(&p0) {
        for k in 0..4 {
            assert_eq!(a[k], (b[k] * 255.0).round() / 255.0);
        }
    }
    assert!(err("b = box() | vcolor_convert(\"c\")").contains("no colour layer"));
    assert!(err("b = box() | vcolor(\"c\", (1, 0, 0)) | vcolor_convert(\"c\", type=\"half\")").contains("type="));
    assert!(err("b = box() | vcolor(\"c\", (1, 0, 0)) | vcolor_convert(\"c\", domain=\"face\")").contains("point"));
}
