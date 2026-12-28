//! Measured orthographic camera + reference fit (IoU, contour distances, profile tolerance verdict).
use marmor_core::fit::{fit_reference, FitOptions, RefCalibration};
use marmor_core::image::decode_image;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::make_box;
use marmor_core::render::{
    encode_png_rgb_bytes, render_measured_png_bytes, render_measured_rgba, silhouette_mask, MeasuredCamera,
    MeasuredMode, MeasuredSpec,
};
use serde_json::json;

/// Box spanning x in [-1, 3], y in [-1, 1], z in [-0.5, 1.5].
fn test_box() -> PolyMesh {
    let mut b = make_box(4.0, 2.0, 2.0, 1);
    let bb = b.aabb();
    b.translate(Vec3::new(-1.0 - bb.min.x, -1.0 - bb.min.y, -0.5 - bb.min.z));
    b
}

fn bbox_of(mask: &[u8], w: usize) -> (usize, usize, usize, usize, usize) {
    let (mut x0, mut y0, mut x1, mut y1, mut n) = (usize::MAX, usize::MAX, 0, 0, 0);
    for (i, &m) in mask.iter().enumerate() {
        if m != 0 {
            let (x, y) = (i % w, i / w);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
            n += 1;
        }
    }
    (x0, y0, x1, y1, n)
}

#[test]
fn measured_camera_is_pixel_exact_on_a_box() {
    let b = test_box();
    // front: right +x, up +z; model origin at the image centre (32, 24); 10 px per unit
    let cam = MeasuredCamera::from_view_center("front", Vec3::ZERO, [10.0, 10.0], 64, 48).expect("cam");
    assert_eq!(cam.origin_px, [32.0, 24.0]);
    let m = silhouette_mask(&b, &cam);
    // x -1..3 -> px 22..62 -> columns 22..=61; z -0.5..1.5 -> py 29..9 -> rows 9..=28
    assert_eq!(bbox_of(&m, 64), (22, 9, 61, 28, 40 * 20));

    // back view mirrors x: px = 32 - 10x -> 2..42
    let cam = MeasuredCamera::from_view_center("back", Vec3::ZERO, [10.0, 10.0], 64, 48).expect("cam");
    assert_eq!(bbox_of(&silhouette_mask(&b, &cam), 64), (2, 9, 41, 28, 800));

    // explicit centre shifts the grid by whole pixels: centre x=1 -> origin_px.x = 32 - 10
    let cam = MeasuredCamera::from_view_center("right", Vec3::new(5.0, 0.0, 1.0), [10.0, 10.0], 40, 40).expect("cam");
    // right: u = +y (-1..1), v = +z; origin_px = (20 - 0, 20 + 10) -> px 10..30, py 30-15..30+5 = 15..35
    assert_eq!(bbox_of(&silhouette_mask(&b, &cam), 40), (10, 15, 29, 34, 400));

    // anisotropic scale (a drawing stretched 2x in width)
    let cam = MeasuredCamera::from_view_center("top", Vec3::ZERO, [20.0, 10.0], 100, 40).expect("cam");
    // top: u=+x (-1..3) -> 50-20..50+60 = 30..110 (clipped at 100), v=+y (-1..1) -> 20-10..20+10
    assert_eq!(bbox_of(&silhouette_mask(&b, &cam), 100), (30, 10, 99, 29, 70 * 20));
}

#[test]
fn measured_render_mask_and_transparent_background_are_deterministic() {
    let b = test_box();
    let cam = MeasuredCamera::from_view_center("front", Vec3::ZERO, [10.0, 10.0], 64, 48).expect("cam");
    let mask = silhouette_mask(&b, &cam);
    for mode in [MeasuredMode::Mask, MeasuredMode::Shaded] {
        let rgba = render_measured_rgba(&b, &cam, mode, true).expect("render");
        assert_eq!(rgba.len(), 64 * 48 * 4);
        for (px, &m) in rgba.chunks_exact(4).zip(&mask) {
            assert_eq!(px[3], if m != 0 { 255 } else { 0 }, "alpha must equal the silhouette");
            if mode == MeasuredMode::Mask && m != 0 {
                assert_eq!(&px[..3], &[0, 0, 0]);
            }
        }
        let a = render_measured_png_bytes(&b, &cam, mode, true).expect("png");
        let again = render_measured_png_bytes(&b, &cam, mode, true).expect("png");
        assert_eq!(a, again, "same args must give the same bytes");
        let img = decode_image(&a).expect("decode");
        assert_eq!((img.width, img.height), (64, 48));
        assert_eq!(img.rgba, rgba);
    }
    // opaque mask render: white background
    let rgba = render_measured_rgba(&b, &cam, MeasuredMode::Mask, false).expect("render");
    assert_eq!(&rgba[..4], &[255, 255, 255, 255]);
}

#[test]
fn measured_spec_parses_and_validates() {
    let s = MeasuredSpec::from_json(&json!({
        "right": "-x", "up": "+z", "center": [10, 0, 20], "scale": 4.66, "size": [560, 270],
        "mode": "mask", "background": "transparent"
    }))
    .expect("spec");
    assert_eq!(s.camera.width, 560);
    assert!(s.transparent && s.mode == MeasuredMode::Mask);
    let (px, py) = s.camera.project(Vec3::new(10.0, 0.0, 20.0));
    assert!((px - 280.0).abs() < 1e-9 && (py - 135.0).abs() < 1e-9);
    let o = MeasuredSpec::from_json(&json!({"view": "back", "origin_px": [315, 260], "scale": 4.66, "width": 560, "height": 270}))
        .expect("origin spec");
    assert_eq!(o.camera.origin_px, [315.0, 260.0]);
    for bad in [
        json!({"right": "+x", "up": "-x", "scale": 1, "size": 10}),
        json!({"view": "front", "scale": 0, "size": 10}),
        json!({"view": "front", "scale": 1}),
        json!({"view": "diagonal", "scale": 1, "size": 10}),
        json!({"view": "front", "scale": 1, "size": 10, "zoom": 2}),
        json!({"view": "front", "scale": 1, "size": 100000}),
    ] {
        assert!(MeasuredSpec::from_json(&bad).is_err(), "should reject {bad}");
    }
}

fn no_images(p: &str) -> Result<Vec<u8>, String> {
    Err(format!("no file {p}"))
}

/// Front-view calibration on an 80x40 grid, 10 px per unit, model origin at (40, 20).
fn front_cal(extra: serde_json::Value) -> RefCalibration {
    let mut v = json!({
        "name": "front", "crop": [0, 0, 80, 40], "origin_px": [40, 20], "px_per_unit": 10, "view": "front"
    });
    if let (Some(o), Some(e)) = (v.as_object_mut(), extra.as_object()) {
        for (k, val) in e {
            o.insert(k.clone(), val.clone());
        }
    }
    RefCalibration::from_value(&json!({ "views": [v] })).expect("calibration")
}

/// Box x in [-2, 2], z in [-1, 1] (front view footprint 40 x 20 px).
fn centred_box() -> PolyMesh {
    make_box(4.0, 2.0, 2.0, 1)
}

fn run(cal: &RefCalibration, mesh: &PolyMesh, tol: Option<f64>) -> marmor_core::fit::FitReport {
    let mesh_for = |_: Option<&[String]>| Ok(mesh.clone());
    let opts = FitOptions { tol_px: tol, unit: "mm".into(), ..FitOptions::default() };
    let out = fit_reference(cal, &mesh_for, &no_images, &opts).expect("fit");
    let png = out.overlay_png.expect("overlay");
    assert!(decode_image(&png).is_ok());
    out.report
}

#[test]
fn identical_outline_fits_perfectly() {
    let cal = front_cal(json!({"outline": [[[-2, -1], [2, -1], [2, 1], [-2, 1]]]}));
    let r = run(&cal, &centred_box(), Some(0.5));
    let v = &r.views[0];
    assert_eq!(v.iou, Some(1.0));
    assert!(v.hausdorff_px.expect("h") < 0.1, "{:?}", v.hausdorff_px);
    assert_eq!(v.pass, Some(true));
    assert!(r.pass);
    assert!((v.area_model - 8.0).abs() < 1e-9);
}

#[test]
fn model_short_of_reference_is_reported_inside_with_location() {
    // reference reaches x = 2.5: the model is 0.5 units = 5 px short on the right
    let cal = front_cal(json!({"outline": [[[-2, -1], [2.5, -1], [2.5, 1], [-2, 1]]]}));
    let r = run(&cal, &centred_box(), Some(2.0));
    let v = &r.views[0];
    let iou = v.iou.expect("iou");
    assert!((iou - 4.0 / 4.5).abs() < 1e-3, "iou {iou}");
    let h = v.hausdorff_px.expect("h");
    assert!((h - 5.0).abs() < 0.2, "hausdorff {h}");
    assert!((v.hausdorff_units.expect("hu") - 0.5).abs() < 0.02);
    assert_eq!(v.pass, Some(false));
    assert!(!r.pass);
    let m2r = v.model_to_ref.as_ref().expect("m2r");
    assert!(m2r.max_outside_px < 0.2 && (m2r.max_inside_px - 5.0).abs() < 0.2, "{m2r:?}");
    let w = &v.worst[0];
    assert_eq!(w.side, "inside");
    assert_eq!(w.axes, ["x".to_string(), "z".to_string()]);
    assert!(w.range_a[0] > 1.9 && w.range_a[1] < 2.6, "{:?}", w.range_a);
    assert!(w.text.contains("inside") && w.text.contains("x=2"), "{}", w.text);
    // a looser band accepts it
    let r = run(&cal, &centred_box(), Some(5.5));
    assert_eq!(r.views[0].pass, Some(true));
    assert!(r.text.starts_with("FIT PASS"), "{}", r.text);
}

#[test]
fn model_beyond_reference_is_reported_outside() {
    // reference top at z = 0.7: the model pokes 3 px above it
    let cal = front_cal(json!({"outline": [[[-2, -1], [2, -1], [2, 0.7], [-2, 0.7]]]}));
    let r = run(&cal, &centred_box(), Some(2.0));
    let v = &r.views[0];
    assert!((v.hausdorff_px.expect("h") - 3.0).abs() < 0.2);
    assert!((v.iou.expect("iou") - 1.7 / 2.0).abs() < 1e-3);
    let w = &v.worst[0];
    assert_eq!(w.side, "outside");
    assert!(w.range_b[0] > 0.6 && w.range_b[1] < 1.05, "{:?}", w.range_b);
    assert!(v.within_tol_pct.expect("pct") < 100.0);
}

#[test]
fn mask_image_reference_matches_vector_outline() {
    // a black 45x20 px rectangle (x -2..2.5, z -1..1) on white, same grid as the vector test above
    let (w, h) = (80usize, 40usize);
    let mut rgb = vec![255u8; w * h * 3];
    for y in 10..30 {
        for x in 20..65 {
            rgb[(y * w + x) * 3..(y * w + x) * 3 + 3].copy_from_slice(&[0, 0, 0]);
        }
    }
    let png = encode_png_rgb_bytes(w as u32, h as u32, &rgb);
    let cal = front_cal(json!({"mask": "mask.png"}));
    let mesh = centred_box();
    let mesh_for = |_: Option<&[String]>| Ok(mesh.clone());
    let load = |p: &str| if p == "mask.png" { Ok(png.clone()) } else { Err("missing".to_string()) };
    let out = fit_reference(&cal, &mesh_for, &load, &FitOptions::default()).expect("fit");
    let v = &out.report.views[0];
    assert!((v.iou.expect("iou") - 4.0 / 4.5).abs() < 1e-3);
    assert!((v.hausdorff_px.expect("h") - 5.0).abs() < 0.2, "{:?}", v.hausdorff_px);
    assert_eq!(v.worst[0].side, "inside");
}

#[test]
fn open_trace_measures_reference_to_model_only() {
    // traced top line 3 px above the model top, in image px (z = 1.3 -> py = 7)
    let cal = front_cal(json!({"outline_px": [{"points": [[25, 7], [55, 7]], "closed": false}]}));
    let r = run(&cal, &centred_box(), Some(2.0));
    let v = &r.views[0];
    assert!(v.iou.is_none() && v.model_to_ref.is_none());
    assert!((v.hausdorff_px.expect("h") - 3.0).abs() < 0.2);
    assert_eq!(v.pass, Some(false));
    assert_eq!(v.worst[0].side, "inside");
    // an open trace sitting on the contour passes
    let cal = front_cal(json!({"outline_px": [{"points": [[25, 10], [55, 10]], "closed": false}]}));
    assert_eq!(run(&cal, &centred_box(), Some(1.0)).views[0].pass, Some(true));
}

#[test]
fn informational_views_do_not_gate_the_verdict() {
    let cal = RefCalibration::from_value(&json!({
        "tol_px": 1,
        "views": [
            {"name": "front", "crop": [0, 0, 80, 40], "origin_px": [40, 20], "px_per_unit": 10, "view": "front",
             "outline": [[[-2, -1], [2, -1], [2, 1], [-2, 1]]]},
            {"name": "top", "crop": [0, 0, 80, 40], "origin_px": [40, 20], "px_per_unit": [12, 10], "view": "top",
             "informational": true, "outline": [[[-2, -1], [2, -1], [2, 1], [-2, 1]]]}
        ]
    }))
    .expect("cal");
    let r = run(&cal, &centred_box(), None);
    assert_eq!(r.views[1].pass, Some(true), "anisotropic scale applies to model and outline alike");
    assert!(r.pass);
    assert!(r.text.contains("top (info)"));
}

#[test]
fn calibration_validation_errors_are_specific() {
    let base = json!({"name": "s", "crop": [0, 0, 10, 10], "origin_px": [5, 5], "px_per_unit": 1, "view": "front"});
    let with = |k: &str, v: serde_json::Value| {
        let mut b = base.clone();
        if let Some(o) = b.as_object_mut() {
            o.insert(k.into(), v);
        }
        RefCalibration::from_value(&json!({ "views": [b] }))
    };
    assert!(with("right", json!("+x")).expect_err("half axes").contains("both"));
    let e = RefCalibration::from_value(&json!({"views": [{"name": "s", "crop": [0, 0, 10, 10], "origin_px": [5, 5], "px_per_unit": 1, "right": "+x", "up": "+x"}]}))
        .expect_err("same axes");
    assert!(e.contains("different axes"), "{e}");
    assert!(with("crop", json!([5, 5, 2, 9])).expect_err("bad crop").contains("crop"));
    assert!(with("px_per_unit", json!(-1)).expect_err("bad scale").contains("positive"));
    assert!(with("outline", json!([[[0, 0], [1, 1]]])).expect_err("short").contains("at least 3"));
    assert!(with("colour", json!(1)).expect_err("unknown").contains("unknown view key"));
    let e = RefCalibration::from_value(&json!({"views": [{"name": "s", "px_per_unit": 1, "view": "front"}]}))
        .expect_err("missing origin");
    assert!(e.contains("origin_px"), "{e}");
    // crop beyond the image is caught at fit time
    let cal = RefCalibration::from_value(&json!({"image": "a.png", "views": [base]})).expect("cal");
    let png = encode_png_rgb_bytes(4, 4, &[255; 48]);
    let mesh = centred_box();
    let err = fit_reference(&cal, &|_| Ok(mesh.clone()), &|_| Ok(png.clone()), &FitOptions::default())
        .expect_err("crop outside image");
    assert!(err.contains("exceeds"), "{err}");
    // echo
    let cal = front_cal(json!({}));
    let echo = cal.echo_text();
    assert!(echo.contains("x = (px - 40)/10, z = (20 - py)/10"), "{echo}");
}

#[test]
fn a_contour_at_exactly_the_tolerance_is_inside() {
    // The reference is the model's outline moved (1.2, 1.6) px: 2 px exactly at the corners, the
    // largest deviation. Measured on the fit lattice it can read a little over 2 px; at the
    // tolerance is inside, so tol = 2 passes and a smaller tolerance fails.
    let (dx, dz) = (0.12, 0.16);
    let cal = front_cal(json!({"outline": [[[-2.0 + dx, -1.0 + dz], [2.0 + dx, -1.0 + dz], [2.0 + dx, 1.0 + dz], [-2.0 + dx, 1.0 + dz]]]}));
    let r = run(&cal, &centred_box(), Some(2.0));
    let v = &r.views[0];
    let h = v.hausdorff_px.expect("h");
    assert!((h - 2.0).abs() <= 0.125 + 1e-9, "hausdorff {h}");
    assert_eq!(v.pass, Some(true), "{}", r.text);
    assert_eq!(v.within_tol_pct, Some(100.0));
    assert!(v.worst.iter().all(|w| w.within_tol), "{}", r.text);
    let r = run(&cal, &centred_box(), Some(1.8));
    assert_eq!(r.views[0].pass, Some(false), "{}", r.text);
    // A view with a point out of band never reads 100.0% in the text.
    assert!(!r.text.contains("in-band=100.0%"), "{}", r.text);
}

/// Five teeth (x in [-2, 2], z in [-1, 1]) with four slits of 0.2 units (2 px at 10 px per unit)
/// seen along the slits, like heat-sink fins.
fn comb() -> PolyMesh {
    let mut m = PolyMesh::new();
    for i in 0..5 {
        let mut t = make_box(0.64, 2.0, 2.0, 1);
        let x0 = -2.0 + i as f64 * 0.84;
        let bb = t.aabb();
        t.translate(Vec3::new(x0 - bb.min.x, -1.0 - bb.min.y, -1.0 - bb.min.z));
        m.append_mesh(&t);
    }
    m
}

#[test]
fn fill_holes_counts_narrow_slits_of_the_model_as_solid() {
    let outline = json!([[[-2, -1], [2, -1], [2, 1], [-2, 1]]]);
    let cal = front_cal(json!({"outline": outline}));
    let striped = run(&cal, &comb(), Some(2.0));
    let iou0 = striped.views[0].iou.expect("iou");
    assert!(iou0 < 0.85, "slits must show without the option: IoU {iou0}");
    assert_eq!(striped.views[0].pass, Some(false));
    // Slits 2 px wide close under fill_holes = 3 px; the outline then fits.
    let cal = front_cal(json!({"outline": outline, "fill_holes": 3}));
    let filled = run(&cal, &comb(), Some(2.0));
    let v = &filled.views[0];
    assert!(v.iou.expect("iou") > 0.98, "{}", filled.text);
    assert_eq!(v.pass, Some(true), "{}", filled.text);
    assert!(v.notes.iter().any(|n| n.contains("fill_holes")), "{:?}", v.notes);
    assert!(cal.echo_text().contains("filled"), "{}", cal.echo_text());
    // A width below the slits leaves them open; `true` fills only enclosed holes (these are open).
    for narrow in [json!(1), json!(true)] {
        let cal = front_cal(json!({"outline": outline, "fill_holes": narrow}));
        let r = run(&cal, &comb(), Some(2.0));
        assert!(r.views[0].iou.expect("iou") < 0.85, "{narrow}: {}", r.text);
    }
    // An enclosed hole (a window through a plate) is filled by `true`.
    let plate = {
        // Plate with a window: four bars around a 1 x 0.6 opening.
        let mut m = PolyMesh::new();
        for (w, h, cx, cz) in [(4.0, 0.7, 0.0, -0.65), (4.0, 0.7, 0.0, 0.65), (1.5, 0.6, -1.25, 0.0), (1.5, 0.6, 1.25, 0.0)] {
            let mut b = make_box(w, 2.0, h, 1);
            let bb = b.aabb();
            let c = (bb.min + bb.max) * 0.5;
            b.translate(Vec3::new(cx - c.x, -c.y, cz - c.z));
            m.append_mesh(&b);
        }
        m
    };
    let cal = front_cal(json!({"outline": outline}));
    assert!(run(&cal, &plate, Some(2.0)).views[0].iou.expect("iou") < 0.95);
    let cal = front_cal(json!({"outline": outline, "fill_holes": true}));
    let r = run(&cal, &plate, Some(2.0));
    assert!(r.views[0].iou.expect("iou") > 0.99, "{}", r.text);
    // `fill_slits` closes the narrow ones and leaves the window open.
    let cal = front_cal(json!({"outline": outline, "fill_slits": 3}));
    let r = run(&cal, &plate, Some(2.0));
    assert!(r.views[0].iou.expect("iou") < 0.95, "{}", r.text);
    let r = run(&cal, &comb(), Some(2.0));
    assert!(r.views[0].iou.expect("iou") > 0.98 && r.views[0].notes.iter().any(|n| n.contains("fill_slits")), "{}", r.text);
    assert!(cal.echo_text().contains("model slits < 3px filled"), "{}", cal.echo_text());
    for bad in [json!(0), json!(true)] {
        let e = RefCalibration::from_value(&json!({"views": [{"name": "s", "crop": [0, 0, 10, 10], "origin_px": [5, 5], "px_per_unit": 1, "view": "front", "fill_slits": bad}]})).expect_err("bad fill_slits");
        assert!(e.contains("fill_slits"), "{e}");
    }
    // Bad values are refused.
    for bad in [json!(0), json!(-2), json!("wide")] {
        let e = RefCalibration::from_value(&json!({"views": [{"name": "s", "crop": [0, 0, 10, 10], "origin_px": [5, 5], "px_per_unit": 1, "view": "front", "fill_holes": bad}]}))
            .expect_err("bad fill_holes");
        assert!(e.contains("fill_holes"), "{e}");
    }
}
