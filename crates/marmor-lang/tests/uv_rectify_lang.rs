//! `uv_rectify`: tailored pieces as straight rectangles.

use marmor_core::fmath::Fmath;
use marmor_core::scene::Scene;
use marmor_core::PolyMesh;
use marmor_lang::{eval_script, Dialect};

fn run(code: &str) -> Result<(Scene, String), String> {
    let mut s = Scene::new();
    s.strict_manifold = true;
    match eval_script(&mut s, Dialect::Pipe, code) {
        Ok(o) if o.ok => Ok((s, o.text)),
        Ok(o) => Err(o.text),
        Err(e) => Err(e),
    }
}

fn part(code: &str) -> (PolyMesh, String) {
    let (s, text) = run(code).unwrap_or_else(|e| panic!("{e}\n{code}"));
    (PolyMesh::clone(s.get_part("p").expect("p")), text)
}

fn fails(code: &str) -> String {
    run(code).map(|r| r.1).expect_err(code)
}

/// The lowest and highest UV of the faces that `pick` takes, and how many different u and v they have.
fn spread(m: &PolyMesh, pick: impl Fn(usize) -> bool) -> ([f32; 4], usize, usize) {
    let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    let (mut us, mut vs) = (Vec::new(), Vec::new());
    for (_, f) in m.faces.iter().enumerate().filter(|(fi, _)| pick(*fi)) {
        for q in &f.uvs {
            b = [b[0].fmin(q[0]), b[1].fmin(q[1]), b[2].fmax(q[0]), b[3].fmax(q[1])];
            us.push((q[0] * 1e5).round() as i64);
            vs.push((q[1] * 1e5).round() as i64);
        }
    }
    for l in [&mut us, &mut vs] {
        l.sort_unstable();
        l.dedup();
    }
    (b, us.len(), vs.len())
}

#[test]
fn a_grid_of_quads_fills_the_region_as_a_straight_rectangle() {
    let (m, text) = part("p = grid(2, 1, nx=8, ny=4) | set_position(\"(x + 0.3*y*y, y, 0.4*sin(2*x))\") | uv_rectify(region=((0.1, 0.2), (0.9, 0.5)), up=(0, 1, 0))");
    let (b, us, vs) = spread(&m, |_| true);
    assert!((b[0] - 0.1).abs() < 1e-6 && (b[1] - 0.2).abs() < 1e-6 && (b[2] - 0.9).abs() < 1e-6 && (b[3] - 0.5).abs() < 1e-6, "{b:?}");
    assert_eq!((us, vs), (9, 5), "straight columns and rows");
    assert!(text.contains("uv_rectify: 1 piece(s) of 32 quads") && m.own_uvs, "{text}");
    // Every quad keeps its side: nothing is mirrored. v runs up where the piece stands up.
    let (m, _) = part("p = grid(2, 1, nx=8, ny=4) | rotate(90, 0, 0) | uv_rectify()");
    for f in &m.faces {
        let area: f32 = (0..4).map(|c| f.uvs[c][0] * f.uvs[(c + 1) % 4][1] - f.uvs[(c + 1) % 4][0] * f.uvs[c][1]).sum();
        assert!(area > 0.0);
        for c in 0..4 {
            let (a, b) = (m.verts[f.verts[c]], m.verts[f.verts[(c + 1) % 4]]);
            let (du, dv) = (f.uvs[(c + 1) % 4][0] - f.uvs[c][0], f.uvs[(c + 1) % 4][1] - f.uvs[c][1]);
            assert!(if (b.z - a.z).abs() > 1e-6 { f64::from(dv) * (b.z - a.z) > 0.0 && du.abs() < 1e-6 } else { dv.abs() < 1e-6 });
        }
    }
    // One scale for all pieces, true proportions: 2 by 1.
    let (b, _, _) = spread(&m, |_| true);
    assert!(((b[2] - b[0]) / (b[3] - b[1]) - 2.0).abs() < 1e-3, "{b:?}");
}

#[test]
fn a_piece_is_cut_at_its_seams_and_refused_where_it_is_no_grid() {
    // The side of a tube goes round: without a seam it closes on itself.
    let tube = "p = cyl(0.3, 2, 12) | subdivide(1)";
    let e = fails(&format!("{tube} | seam(\"boundary(side)\") | uv_rectify(faces=\"side\")"));
    assert!(e.contains("closes on itself") && e.contains("near (") && e.contains("seam()"), "{e}");
    // The primitive's own islands have a seam along the side; the caps are fans of triangles.
    let (m, _) = part(&format!("{tube} | uv_rectify(faces=\"side\", region=((0, 0), (1, 0.7)))"));
    let side = |fi: usize| m.face_normal(fi).normalized().z.abs() < 0.5;
    let (b, us, vs) = spread(&m, side);
    assert!(b[0].abs() < 1e-6 && (b[2] - 1.0).abs() < 1e-6 && (b[3] - 0.7).abs() < 1e-6, "{b:?}");
    assert_eq!((us, vs), (25, 3));
    // Two pieces need a choice, or no region.
    let two = "p = box(1, 1, 1) | subdivide(1) | seam(\"all\") | clear_seam() | seam(\"boundary(top) or boundary(bottom)\")";
    let e = fails(&format!("{two} | uv_rectify(faces=\"top or bottom\", region=((0,0),(1,1)))"));
    assert!(e.contains("takes one piece, and there are 2"), "{e}");
    let (_, text) = part(&format!("{two} | uv_rectify(faces=\"top or bottom\")"));
    assert!(text.contains("2 piece(s) of 8 quads") && text.contains("packed at one scale"), "{text}");
    // Where three quads meet at the corner of a box there is no grid.
    let e = fails("p = box(1, 1, 1) | subdivide(1) | seam(\"boundary(bottom)\") | uv_rectify(faces=\"top or front or right\")");
    assert!(e.contains("no grid that lies flat"), "{e}");
    let e = fails("p = cyl(0.3, 2, 12) | uv_rectify()");
    assert!(e.contains("are no quads"), "{e}");
}

#[test]
fn without_a_region_the_strips_lie_in_the_unit_square() {
    for part in ["grid(1, 2, nx=4, ny=8)", "grid(3, 2)", "grid(3, 2, nx=6, ny=4)", "cyl(0.1, 4, 12, at=(7, 0, 0)) | subdivide(1)"] {
        let faces = if part.starts_with("cyl") { "faces=\"side\"" } else { "" };
        let (m, _) = self::part(&format!("p = {part} | uv_rectify({faces})"));
        let (b, _, _) = spread(&m, |fi| faces.is_empty() || m.face_normal(fi).normalized().z.abs() < 0.5);
        assert!(b.iter().all(|x| (-1e-6..=1.000_001).contains(x)), "{part}: {b:?}");
    }
}
