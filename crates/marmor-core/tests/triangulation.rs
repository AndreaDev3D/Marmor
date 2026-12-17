//! Face triangulation must tile concave n-gons exactly: every output triangle has the face's
//! orientation and the unsigned triangle areas sum to the polygon area (no triangle outside the
//! outline, no overlap). Signed-volume checks cannot catch a wrong diagonal, so test the tiling.

use marmor_core::fmath::Fmath;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;

fn polygon_area(pts: &[(f64, f64)]) -> f64 {
    let n = pts.len();
    (0..n)
        .map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            a.0 * b.1 - b.0 * a.1
        })
        .sum::<f64>()
        * 0.5
}

/// Build a single planar face (z = 0, CCW) and return (signed areas of its triangles, polygon area).
fn tile(pts: &[(f64, f64)]) -> (Vec<f64>, f64) {
    let mut m = PolyMesh::new();
    let idx: Vec<usize> = pts.iter().map(|&(x, y)| m.add_vert(Vec3::new(x, y, 0.0))).collect();
    let fi = m.add_face(idx, 0, None);
    let tris = m.triangulate_face(fi);
    let areas = tris
        .iter()
        .map(|&[a, b, c]| {
            let (p, q, r) = (m.verts[a], m.verts[b], m.verts[c]);
            0.5 * ((q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x))
        })
        .collect();
    (areas, polygon_area(pts))
}

fn assert_tiles(name: &str, pts: &[(f64, f64)]) {
    let (areas, signed) = tile(pts);
    // Triangles must share the winding of the polygon itself (CW input → CW triangles).
    let (sign, want) = (signed.signum(), signed.abs());
    assert_eq!(areas.len(), pts.len() - 2, "{name}: expected n-2 triangles");
    for (i, a) in areas.iter().enumerate() {
        assert!(a * sign > -1e-12, "{name}: triangle {i} is flipped (signed area {a})");
    }
    let got: f64 = areas.iter().map(|a| a.abs()).sum();
    assert!((got - want).abs() < 1e-9 * want.fmax(1.0), "{name}: triangles cover {got}, polygon area is {want}");
}

#[test]
fn concave_quad_uses_the_inner_diagonal() {
    // Tall thin arrowhead: the outer diagonal (0-2) is the shorter one.
    assert_tiles("arrow", &[(0.0, 0.0), (0.2, 3.0), (0.4, 0.0), (0.2, 0.05)]);
    // Same shape starting at every vertex.
    let base = [(0.0, 0.0), (0.2, 3.0), (0.4, 0.0), (0.2, 0.05)];
    for s in 0..4 {
        let rot: Vec<_> = (0..4).map(|i| base[(i + s) % 4]).collect();
        assert_tiles(&format!("arrow@{s}"), &rot);
        let rev: Vec<_> = rot.iter().rev().copied().collect();
        assert_tiles(&format!("arrow-ccw@{s}"), &rev);
    }
}

#[test]
fn collinear_vertices_do_not_block_ears() {
    // Bottom edge split by collinear points, sawtooth top.
    assert_tiles(
        "comb",
        &[
            (0.0, 0.0), (1.0, 0.0), (2.0, 0.0), (3.0, 0.0), (4.0, 0.0), (4.0, 1.0), (3.5, 2.0), (3.0, 1.0),
            (2.5, 2.0), (2.0, 1.0), (1.5, 2.0), (1.0, 1.0), (0.5, 2.0), (0.0, 1.0),
        ],
    );
    // L-shape with a collinear point on the inner corner's extension.
    assert_tiles("L", &[(0.0, 0.0), (3.0, 0.0), (3.0, 1.0), (2.0, 1.0), (1.0, 1.0), (1.0, 3.0), (0.0, 3.0)]);
}

#[test]
fn keyhole_bridge_with_duplicate_positions() {
    // Square with a square hole joined by a zero-width bridge: positions repeat (separate indices).
    assert_tiles(
        "keyhole",
        &[
            (0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0), (0.0, 2.0), (1.0, 2.0), (1.0, 3.0), (3.0, 3.0),
            (3.0, 1.0), (1.0, 1.0), (1.0, 2.0), (0.0, 2.0),
        ],
    );
}

#[test]
fn rounded_concave_outlines() {
    // Star polygons with many spikes (deeply concave, near-degenerate ears).
    for spikes in [5usize, 9, 17, 40] {
        let pts: Vec<_> = (0..2 * spikes)
            .map(|i| {
                let a = std::f64::consts::PI * i as f64 / spikes as f64;
                let r = if i % 2 == 0 { 1.0 } else { 0.18 };
                (r * a.fcos(), r * a.fsin())
            })
            .collect();
        assert_tiles(&format!("star{spikes}"), &pts);
    }
    // C-shape: a slot with a round inner end (half-circle arc, concave), like a bracket outline.
    let mut c = vec![(0.0, 0.0), (3.0, 0.0), (3.0, 0.6)];
    for i in 0..=12 {
        let a = -std::f64::consts::FRAC_PI_2 - std::f64::consts::PI * i as f64 / 12.0;
        c.push((1.2 + 0.9 * a.fcos(), 1.5 + 0.9 * a.fsin()));
    }
    c.extend([(3.0, 2.4), (3.0, 3.0), (0.0, 3.0)]);
    assert!(polygon_area(&c) > 0.0);
    assert_tiles("C", &c);
}

// ---- One robust triangulation for every consumer: quality and exact tiling on nasty polygons ----

/// Triangles of a planar z=0 face as 2D points: the export triangulation (`triangulate_face_out`)
/// or the modelling one (`triangulate_face`).
fn tris_2d_with(pts: &[(f64, f64)], out: bool) -> Vec<[(f64, f64); 3]> {
    let mut m = PolyMesh::new();
    let idx: Vec<usize> = pts.iter().map(|&(x, y)| m.add_vert(Vec3::new(x, y, 0.0))).collect();
    let fi = m.add_face(idx, 0, None);
    let tris = if out { m.triangulate_face_out(fi) } else { m.triangulate_face(fi) };
    tris.iter().map(|t| t.map(|v| (m.verts[v].x, m.verts[v].y))).collect()
}

fn tris_2d(pts: &[(f64, f64)]) -> Vec<[(f64, f64); 3]> {
    tris_2d_with(pts, true)
}

fn min_angle_deg(t: &[(f64, f64); 3]) -> f64 {
    (0..3)
        .map(|i| {
            let (a, b, c) = (t[i], t[(i + 1) % 3], t[(i + 2) % 3]);
            let (u, v) = ((b.0 - a.0, b.1 - a.1), (c.0 - a.0, c.1 - a.1));
            let cr = (u.0 * v.1 - u.1 * v.0).abs();
            let dt = u.0 * v.0 + u.1 * v.1;
            cr.fatan2(dt).to_degrees()
        })
        .fold(f64::MAX, f64::fmin)
}

/// n-2 triangles, all with the polygon's orientation and a real area, tiling it exactly, and no
/// triangle with a smaller angle than `min_deg`.
fn assert_quality(name: &str, pts: &[(f64, f64)], min_deg: f64) {
    let tris = tris_2d(pts);
    let want = polygon_area(pts);
    assert!(want > 0.0, "{name}: test polygon must be CCW");
    assert_eq!(tris.len(), pts.len() - 2, "{name}: expected n-2 triangles");
    let mut sum = 0.0;
    let mut worst = f64::MAX;
    for (i, t) in tris.iter().enumerate() {
        let a = 0.5 * ((t[1].0 - t[0].0) * (t[2].1 - t[0].1) - (t[1].1 - t[0].1) * (t[2].0 - t[0].0));
        assert!(a > 1e-9 * want, "{name}: triangle {i} has area {a:e} (zero-area or flipped)");
        sum += a;
        worst = worst.fmin(min_angle_deg(t));
    }
    assert!((sum - want).abs() < 1e-9 * want, "{name}: triangles cover {sum}, polygon area is {want}");
    assert!(worst >= min_deg, "{name}: smallest triangle angle {worst:.3} deg < {min_deg} deg");
    // The modelling triangulation tiles the same polygon, also without a zero-area triangle.
    let stable = tris_2d_with(pts, false);
    assert_eq!(stable.len(), pts.len() - 2, "{name}: modelling triangulation: expected n-2 triangles");
    let mut sum = 0.0;
    for t in &stable {
        let a = 0.5 * ((t[1].0 - t[0].0) * (t[2].1 - t[0].1) - (t[1].1 - t[0].1) * (t[2].0 - t[0].0));
        assert!(a > 1e-9 * want, "{name}: modelling triangulation has a zero-area or flipped triangle ({a:e})");
        sum += a;
    }
    assert!((sum - want).abs() < 1e-9 * want, "{name}: modelling triangles cover {sum}, polygon area is {want}");
}

fn run(a: (f64, f64), b: (f64, f64), k: usize) -> Vec<(f64, f64)> {
    (0..k).map(|i| {
        let t = i as f64 / k as f64;
        (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
    })
    .collect()
}

#[test]
fn collinear_runs_are_never_fanned() {
    // Rectangle with every side split into collinear points (a boolean seam outline).
    let mut r = run((0.0, 0.0), (4.0, 0.0), 12);
    r.extend(run((4.0, 0.0), (4.0, 1.0), 5));
    r.extend(run((4.0, 1.0), (0.0, 1.0), 7));
    r.extend(run((0.0, 1.0), (0.0, 0.0), 3));
    assert_quality("split rectangle", &r, 10.0);
    // Long groove strip: points on both long sides at unrelated spacings.
    let mut g = run((0.0, 0.0), (6.0, 0.0), 37);
    g.extend(run((6.0, 0.0), (6.0, 0.02), 1));
    g.extend(run((6.0, 0.02), (0.0, 0.02), 23));
    g.extend(run((0.0, 0.02), (0.0, 0.0), 1));
    assert_quality("groove strip", &g, 0.1);
    // A triangle with a collinear run on one side: only the apex fan exists, but none is degenerate.
    let mut t = run((0.0, 0.0), (2.0, 0.0), 9);
    t.push((2.0, 0.0));
    t.push((1.0, 1.5));
    assert_quality("split triangle", &t, 5.0);
    // Quad with one straight corner must be split at that corner.
    assert_quality("quad with straight corner", &[(0.0, 0.0), (1.0, 0.0), (2.0, 0.0), (1.0, 0.1)], 2.0);
    assert_quality("quad with straight corner rotated", &[(1.0, 0.0), (2.0, 0.0), (1.0, 0.1), (0.0, 0.0)], 2.0);
}

#[test]
fn near_degenerate_ears_are_not_clipped() {
    // A corner off the straight line by 1e-10: clipping it would make a zero-area triangle.
    let mut p = vec![(0.0, 0.0), (1.0, 1e-10), (2.0, 0.0), (3.0, -1e-10), (4.0, 0.0)];
    p.extend([(4.0, 1.0), (2.0, 1.3), (0.0, 1.0)]);
    assert_quality("wobbly edge", &p, 5.0);
    // Two very close corners (a sliver notch) next to a long edge.
    let notch = [(0.0, 0.0), (3.0, 0.0), (3.0, 1.0), (1.5000001, 1.0), (1.5, 0.999), (1.4999999, 1.0), (0.0, 1.0)];
    assert_quality("sliver notch", &notch, 1e-5);
}

#[test]
fn bridged_holes_and_reflex_chains() {
    // Square with a hole joined by a zero-width bridge (face_restore's two-polygon form), with
    // collinear points on the outer and inner loops.
    let mut k = run((0.0, 0.0), (4.0, 0.0), 4);
    k.extend(run((4.0, 0.0), (4.0, 4.0), 4));
    k.extend(run((4.0, 4.0), (0.0, 4.0), 4));
    k.extend(run((0.0, 4.0), (0.0, 2.0), 1));
    k.push((0.0, 2.0));
    k.extend([(1.0, 2.0), (1.0, 3.0), (2.0, 3.0), (3.0, 3.0), (3.0, 2.0), (3.0, 1.0), (2.0, 1.0), (1.0, 1.0), (1.0, 2.0)]);
    k.push((0.0, 2.0));
    k.extend(run((0.0, 2.0), (0.0, 0.0), 2).into_iter().skip(1));
    let tris = tris_2d(&k);
    let want = polygon_area(&k);
    let sum: f64 = tris.iter().map(|t| 0.5 * ((t[1].0 - t[0].0) * (t[2].1 - t[0].1) - (t[1].1 - t[0].1) * (t[2].0 - t[0].0))).sum();
    assert!((sum - want).abs() < 1e-9 * want, "keyhole: cover {sum} vs {want}");
    for t in &tris {
        let a = 0.5 * ((t[1].0 - t[0].0) * (t[2].1 - t[0].1) - (t[1].1 - t[0].1) * (t[2].0 - t[0].0));
        assert!(a > 1e-9, "keyhole: degenerate triangle {t:?}");
    }
    // Comb with a long reflex chain (concave arc) between teeth.
    let mut comb = vec![(0.0, 0.0), (5.0, 0.0), (5.0, 2.0)];
    for i in 0..=20 {
        let a = std::f64::consts::PI * i as f64 / 20.0;
        comb.push((2.5 + 2.0 * a.fcos(), 2.0 - 1.5 * a.fsin()));
    }
    comb.push((0.0, 2.0));
    assert_quality("reflex arc", &comb, 1.0);
}

#[test]
fn non_planar_faces_follow_the_projection_rule() {
    // Twisted quad: shorter 3D diagonal; non-planar hexagon: every triangle faces like the face.
    let mut m = PolyMesh::new();
    let q: Vec<usize> = [(0.0, 0.0, 0.0), (1.0, 0.0, 0.3), (1.2, 1.0, 0.0), (0.0, 1.0, 0.3)]
        .iter()
        .map(|&(x, y, z)| m.add_vert(Vec3::new(x, y, z)))
        .collect();
    let fq = m.add_face(q.clone(), 0, None);
    let h: Vec<usize> = (0..6)
        .map(|i| {
            let a = std::f64::consts::TAU * i as f64 / 6.0;
            m.add_vert(Vec3::new(a.fcos(), a.fsin(), 0.2 * (3.0 * a).fcos()))
        })
        .collect();
    let fh = m.add_face(h, 0, None);
    for fi in [fq, fh] {
        let n = m.face_normal(fi);
        // Warped faces: both triangulations give the same triangles (the same surface everywhere).
        assert_eq!(m.triangulate_face(fi), m.triangulate_face_out(fi), "face {fi}");
        for [a, b, c] in m.triangulate_face(fi) {
            let tn = (m.verts[b] - m.verts[a]).cross(m.verts[c] - m.verts[a]);
            assert!(tn.dot(n) > 1e-6, "face {fi}: triangle faces away from the face normal");
        }
    }
    let t = m.triangulate_face(fq);
    let d02 = (m.verts[q[0]] - m.verts[q[2]]).len_sq();
    let d13 = (m.verts[q[1]] - m.verts[q[3]]).len_sq();
    let diag = if d02 <= d13 { (q[0], q[2]) } else { (q[1], q[3]) };
    assert!(t.iter().all(|tri| tri.contains(&diag.0) && tri.contains(&diag.1)), "twisted quad must use the shorter diagonal");
}

/// Two faces sharing a two-edge path through a vertex only they use (QA r4 B3): split on their
/// own, both can clip the ear at that vertex and cut the same diagonal, so the triangle mesh has
/// the same triangle twice. The mesh-level triangulation must keep them apart.
#[test]
fn faces_sharing_a_two_edge_path_do_not_cut_the_same_diagonal() {
    use marmor_core::triangulate::resolve_clashes;
    use smallvec::SmallVec;
    let mut m = PolyMesh::new();
    for p in [(0., 0., 0.), (1., 0., 0.), (1., 1., 0.), (0., 1., 0.), (0., 0., 1.), (1., 0., 1.), (1., 1., 1.), (0., 1., 1.), (0.5, -0.001, 1.001)] {
        m.add_vert(Vec3::new(p.0, p.1, p.2));
    }
    for f in [vec![4, 8, 5, 6, 7], vec![0, 1, 5, 8, 4], vec![0, 3, 2, 1], vec![3, 7, 6, 2], vec![0, 4, 7, 3], vec![1, 2, 6, 5]] {
        m.add_face(f, 0, None);
    }
    assert!(marmor_core::invariants::MeshInvariants::compute(&m).is_valid_solid());
    let closed = |m: &PolyMesh, tris: &[SmallVec<[[usize; 3]; 2]>]| {
        let mut dir = Vec::new();
        for (fi, t) in tris.iter().enumerate() {
            let fv = &m.faces[fi].verts;
            for tri in t {
                for k in 0..3 {
                    dir.push((fv[tri[k]], fv[tri[(k + 1) % 3]]));
                }
            }
        }
        dir.sort_unstable();
        !dir.windows(2).any(|w| w[0] == w[1]) && dir.iter().all(|&(a, b)| dir.binary_search(&(b, a)).is_ok())
    };
    // Both pentagons clip the ear at vertex 8 (the diagonal 4-5 twice).
    let mut tris: Vec<Option<SmallVec<[[usize; 3]; 2]>>> = (0..m.faces.len()).map(|fi| Some(m.triangulate_face_corners_out(fi).into_iter().collect())).collect();
    tris[0] = Some(SmallVec::from_slice(&[[0, 1, 2], [0, 2, 3], [0, 3, 4]]));
    tris[1] = Some(SmallVec::from_slice(&[[2, 3, 4], [0, 1, 2], [0, 2, 4]]));
    let clashing: Vec<_> = tris.iter().map(|t| t.clone().unwrap()).collect();
    assert!(!closed(&m, &clashing), "the crafted split must clash");
    resolve_clashes(&m, &mut tris, true).unwrap();
    let fixed: Vec<_> = tris.into_iter().map(Option::unwrap).collect();
    assert!(closed(&m, &fixed), "{fixed:?}");
    // And the export path gives a closed mesh by itself.
    assert!(closed(&m, &m.export_triangles().unwrap()));
}

/// Three faces a bevel left on a hull panel (QA artist report, coordinates in mm as exported):
/// an 11-gon, a pentagon and a folded sliver triangle (area 6.5e-10) that shares two edges with
/// the 11-gon, so its middle vertex belongs to those two faces only. The 11-gon's own last ear is
/// the sliver again, so the face-by-face triangle soup had the same triangle twice and every
/// imprint or boolean on the part failed, however far from these faces it cut. The patch is
/// closed into a solid by a fan to a point 1 mm behind it.
fn hull_patch_with_folded_flap() -> PolyMesh {
    let pts: [(usize, [f64; 3]); 14] = [
        (60974, [121.812716, -105.307319, 27.414416]),
        (60975, [121.816855, -105.306907, 27.415046]),
        (39608, [121.834985, -105.30577, 27.416801]),
        (39607, [122.298833, -105.300138, 27.426442]),
        (60976, [122.934175, -104.925641, 27.991225]),
        (39868, [122.400119, -104.923856, 27.992561]),
        (39864, [122.38533, -104.923701, 27.992757]),
        (39863, [121.846957, -104.933224, 27.977077]),
        (39857, [121.806386, -104.932591, 27.977926]),
        (39859, [121.805773, -104.932601, 27.97791]),
        (39858, [121.804015, -104.93263, 27.977862]),
        (39851, [121.267566, -104.758258, 28.412026]),
        (61132, [121.803654, -104.932631, 27.977863]),
        (39852, [121.797691, -104.755858, 28.411035]),
    ];
    let mut m = PolyMesh::new();
    let id = |k: usize| pts.iter().position(|p| p.0 == k).expect("vertex");
    for (_, p) in &pts {
        m.add_vert(Vec3::new(p[0], p[1], p[2]));
    }
    let ngon = [60974, 60975, 39608, 39607, 60976, 39868, 39864, 39863, 39857, 39859, 39858];
    let flap = [39857, 39858, 39859];
    let penta = [39851, 61132, 39858, 39857, 39852];
    for f in [&ngon[..], &flap[..], &penta[..]] {
        m.add_face(f.iter().map(|&k| id(k)).collect::<Vec<_>>(), 1, None);
    }
    let rim = [39858, 60974, 60975, 39608, 39607, 60976, 39868, 39864, 39863, 39857, 39852, 39851, 61132];
    let n = (0..3).map(|fi| m.face_normal(fi) * m.face_area(fi)).fold(Vec3::ZERO, |a, b| a + b).normalized();
    let c = rim.iter().map(|&k| m.verts[id(k)]).fold(Vec3::ZERO, |a, b| a + b) * (1.0 / rim.len() as f64);
    let apex = m.add_vert(c - n);
    for i in 0..rim.len() {
        let (u, v) = (id(rim[i]), id(rim[(i + 1) % rim.len()]));
        m.add_face(vec![v, u, apex], 1, None);
    }
    m
}

#[test]
fn a_folded_flap_far_away_does_not_break_imprint_or_booleans() {
    use marmor_core::boolean::{boolean_op, BoolOp};
    use marmor_core::invariants::MeshInvariants;
    // As exported, the 11-gon is flat, and the ear clipper leaves its needle ears (the sliver
    // among them) for last (triangulate.rs), so the face-by-face triangles no longer clash.
    let flat = hull_patch_with_folded_flap();
    let mut dir: Vec<(usize, usize)> = (0..flat.faces.len()).flat_map(|fi| flat.triangulate_face(fi)).flat_map(|t| [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])]).collect();
    dir.sort_unstable();
    assert!(!dir.windows(2).any(|w| w[0] == w[1]), "the flat patch's per-face triangles clash again");
    // Bent 1e-4 mm out of its plane (past the flat tolerance, where that rule does not apply),
    // the 11-gon's last ear is the sliver again: the kernel's trigger.
    let mut m = flat;
    let lift = m.face_normal(0) * 1e-4;
    m.verts[4] += lift;
    let inv = MeshInvariants::compute(&m);
    assert!(inv.watertight && inv.consistent_winding && inv.non_manifold_edges == 0, "{inv:?}");
    assert!(m.signed_volume() > 0.0);
    // The trigger: the face-by-face triangles use one directed edge twice.
    let mut dir: Vec<(usize, usize)> = (0..m.faces.len()).flat_map(|fi| m.triangulate_face(fi)).flat_map(|t| [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])]).collect();
    dir.sort_unstable();
    assert!(dir.windows(2).any(|w| w[0] == w[1]), "the per-face triangles no longer clash; the test lost its trigger");
    // The kernel's triangles do not.
    let mut dir: Vec<(usize, usize)> = m.kernel_triangles().into_iter().flatten().flat_map(|t| [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])]).collect();
    dir.sort_unstable();
    assert!(!dir.windows(2).any(|w| w[0] == w[1]));
    // A small tool around the fan's apex, 1 mm from the flap.
    let apex = m.verts[m.verts.len() - 1];
    let mut tool = marmor_core::primitives::make_box(0.2, 0.2, 0.2, 2);
    tool.translate(apex);
    let (out, stats) = marmor_core::knife::imprint_solid(&m, &tool, "spot", 3).expect("imprint far from the flap");
    assert!(stats.tagged_faces > 0);
    assert!(MeshInvariants::compute(&out).watertight);
    let cut = boolean_op(&m, &tool, BoolOp::Difference, None, 3).expect("cut far from the flap");
    assert!(cut.signed_volume() < m.signed_volume() && cut.signed_volume() > 0.0);
}
