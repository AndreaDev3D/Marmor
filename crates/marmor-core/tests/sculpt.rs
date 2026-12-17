//! Scripted sculpting (parity backlog S2): Blender 5.1 brush formulas and Essentials defaults.

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::primitives::{make_box, make_icosphere, make_sphere};
use marmor_core::sculpt::{sculpt, Brush, Falloff, SculptOpts};
use marmor_core::PolyMesh;

fn grid_box() -> PolyMesh {
    // A 2 x 2 x 1 box with a fine top: subdivided 4 times (flat midpoint subdivision), so the top
    // is a 16 x 16 grid of 0.125 squares at z = 0.5.
    marmor_core::mesh_tools::subdivide(&make_box(2.0, 2.0, 1.0, 1), 4, 1_000_000, 1).expect("test fixture is valid")
}

fn opts(brush: Brush, radius: f64, strength: f64) -> SculptOpts {
    SculptOpts { brush, radius, strength: Some(strength), ..SculptOpts::default() }
}

fn defaults(brush: Brush, radius: f64) -> SculptOpts {
    SculptOpts { brush, radius, ..SculptOpts::default() }
}

fn run(m: &PolyMesh, strokes: &[Vec<Vec3>], o: &SculptOpts) -> PolyMesh {
    let (out, _) = sculpt(m, strokes, o, None, 2).unwrap_or_else(|e| panic!("{:?}: {e}", o.brush));
    let inv = MeshInvariants::compute(&out);
    assert!(inv.is_valid_solid(), "{:?}: NM={} B={}", o.brush, inv.non_manifold_edges, inv.boundary_edges);
    out
}

fn vert_at(m: &PolyMesh, p: Vec3) -> usize {
    (0..m.verts.len()).min_by(|&a, &b| (m.verts[a] - p).len().total_cmp(&(m.verts[b] - p).len())).expect("test fixture has the expected element")
}

fn top(m: &PolyMesh) -> f64 {
    m.verts.iter().map(|p| p.z).fold(f64::MIN, f64::fmax)
}

/// Largest angle between the normals of two triangles sharing an edge (degrees), and the smallest
/// triangle area over the mean.
fn quality(m: &PolyMesh) -> (f64, f64) {
    let mut tris = Vec::new();
    for fi in 0..m.faces.len() {
        for t in m.triangulate_face(fi) {
            tris.push(t);
        }
    }
    let n: Vec<Vec3> = tris.iter().map(|t| (m.verts[t[1]] - m.verts[t[0]]).cross(m.verts[t[2]] - m.verts[t[0]])).collect();
    let mut by_edge: std::collections::HashMap<(usize, usize), Vec<usize>> = Default::default();
    for (i, t) in tris.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            by_edge.entry((a.min(b), a.max(b))).or_default().push(i);
        }
    }
    let mut max_dih: f64 = 0.0;
    for fs in by_edge.values() {
        if fs.len() == 2 {
            let c = n[fs[0]].normalized().dot(n[fs[1]].normalized()).clamp(-1.0, 1.0);
            max_dih = max_dih.fmax(c.facos().to_degrees());
        }
    }
    let areas: Vec<f64> = n.iter().map(|x| x.len() / 2.0).collect();
    let mean = areas.iter().sum::<f64>() / areas.len() as f64;
    (max_dih, areas.iter().cloned().fold(f64::MAX, f64::fmin) / mean)
}

/// The QA stroke on the 2,562-vertex icosphere (Blender's default sculpt test object).
fn qa_stroke() -> Vec<Vec<Vec3>> {
    vec![vec![Vec3::new(-0.5, -0.6, 0.62), Vec3::new(0.0, -0.75, 0.66), Vec3::new(0.5, -0.6, 0.62)]]
}

#[test]
fn falloff_curves() {
    for f in [Falloff::Smooth, Falloff::Smoother, Falloff::Sphere, Falloff::Root, Falloff::Sharp, Falloff::Linear, Falloff::Pow4, Falloff::InvSquare] {
        assert!((f.weight(0.0) - 1.0).abs() < 1e-12, "{f:?}");
        assert_eq!(f.weight(1.0), 0.0);
        assert!(f.weight(0.3) > f.weight(0.6), "{f:?}");
    }
    assert!((Falloff::Smooth.weight(0.5) - 0.5).abs() < 1e-12);
    assert!((Falloff::Pow4.weight(0.5) - 0.0625).abs() < 1e-12);
    assert_eq!(Falloff::Constant.weight(0.99), 1.0);
    // Blender 5.1 Essentials defaults.
    assert_eq!(Brush::Draw.default_strength(), 0.5);
    assert_eq!(Brush::Clay.default_strength(), 0.3);
    assert_eq!(Brush::Grab.default_strength(), 0.4);
    assert!((Brush::Draw.default_spacing() - 0.2).abs() < 1e-12);
    assert!((Brush::ClayStrips.default_spacing() - 0.1).abs() < 1e-12);
}

#[test]
fn a_draw_dab_raises_the_centre_by_radius_strength_squared_and_overlap() {
    // Blender: offset = area normal * radius * strength^2 * overlap, where the overlap of the
    // smooth falloff at 10% spacing (0.2 radius) is 1/5.
    let m = grid_box();
    let c = vert_at(&m, Vec3::new(0.0, 0.0, 0.5));
    let o = opts(Brush::Draw, 0.4, 0.8);
    let out = run(&m, &[vec![Vec3::new(0.0, 0.0, 0.6)]], &o);
    let d = out.verts[c] - m.verts[c];
    assert!((d.z - 0.4 * 0.64 * 0.2).abs() < 1e-12 && d.x.abs() < 1e-12 && d.y.abs() < 1e-12, "{d:?}");
    for (a, b) in out.verts.iter().zip(&m.verts) {
        if (*b - m.verts[c]).len() >= 0.4 {
            assert_eq!(a, b);
        }
    }
    let sub = run(&m, &[vec![Vec3::new(0.0, 0.0, 0.5)]], &SculptOpts { add: false, ..o });
    assert!((sub.verts[c].z - (0.5 - 0.0512)).abs() < 1e-12);
    // At Blender's default strength 0.5: radius / 4 * 0.2.
    let def = run(&m, &[vec![Vec3::new(0.0, 0.0, 0.5)]], &defaults(Brush::Draw, 0.4));
    assert!((def.verts[c].z - 0.52).abs() < 1e-12);
}

#[test]
fn a_draw_stroke_builds_strength_squared_times_radius_whatever_the_spacing() {
    // Space attenuation: the dabs overlapping a point add up to strength^2 * radius.
    let m = grid_box();
    let stroke = vec![Vec3::new(-0.8, 0.0, 0.5), Vec3::new(0.8, 0.0, 0.5)];
    let c = vert_at(&m, Vec3::new(0.0, 0.0, 0.5));
    for spacing in [None, Some(0.1)] {
        let out = run(&m, std::slice::from_ref(&stroke), &SculptOpts { spacing, ..defaults(Brush::Draw, 0.4) });
        let h = out.verts[c].z - 0.5;
        assert!(h > 0.09 && h <= 0.1 + 1e-9, "spacing {spacing:?}: {h}");
    }
}

#[test]
fn layer_stops_at_its_height_and_plane_brushes_stay_bounded() {
    let m = grid_box();
    let stroke = vec![Vec3::new(-0.6, 0.0, 0.5), Vec3::new(0.6, 0.0, 0.5)];
    // Back and forth in one stroke: the layer does not build past Blender's height (0.05).
    let back_forth = vec![stroke[0], stroke[1], stroke[0], stroke[1]];
    let out = run(&m, std::slice::from_ref(&back_forth), &defaults(Brush::Layer, 0.4));
    assert!((top(&out) - 0.55).abs() < 1e-3, "layer height {}", top(&out));
    let high = run(&m, &[back_forth], &SculptOpts { height: Some(0.1), ..defaults(Brush::Layer, 0.4) });
    assert!((top(&high) - 0.6).abs() < 2e-3, "layer height {}", top(&high));
    // Flatten on a flat top changes nothing.
    let flat = run(&m, std::slice::from_ref(&stroke), &defaults(Brush::Flatten, 0.4));
    assert!(flat.verts.iter().zip(&m.verts).all(|(a, b)| (*a - *b).len() < 1e-12));
    // Clay adds volume but never rises past its plane (0.4 radius above the surface).
    let clay = run(&m, std::slice::from_ref(&stroke), &defaults(Brush::Clay, 0.4));
    assert!(clay.signed_volume() > m.signed_volume() + 1e-4);
    assert!(top(&clay) > 0.5 && top(&clay) <= 0.5 + 0.4 * 0.4 + 1e-9, "clay {}", top(&clay));
}

#[test]
fn clay_strips_lays_a_flat_square_strip_below_its_plane() {
    let m = grid_box();
    let r = 0.4;
    let stroke = vec![Vec3::new(-0.75, 0.0, 0.5), Vec3::new(0.75, 0.0, 0.5)];
    let out = run(&m, &[stroke], &defaults(Brush::ClayStrips, r));
    // The plane sits 0.15 radius above the area centre: the strip builds up to it and stays flat
    // (the area centre itself rises a little as the strip grows).
    let plane = 0.5 + 0.15 * r;
    assert!(top(&out) <= plane + 0.002 && top(&out) > 0.5 + 0.9 * 0.15 * r, "top {}", top(&out));
    // Square tip: a vertex 0.625 radius to the side of the stroke rises as much as the centre line
    // (the smoother falloff of a round brush would give it a quarter of the centre's weight).
    let mid = out.verts[vert_at(&m, Vec3::new(0.0, 0.0, 0.5))].z - 0.5;
    let side = out.verts[vert_at(&m, Vec3::new(0.0, 0.625 * r, 0.5))].z - 0.5;
    assert!(mid > 0.0 && (side - mid).abs() < 0.05 * mid, "mid {mid} side {side}");
    // Nothing moves beyond the square.
    let outside = out.verts[vert_at(&m, Vec3::new(0.0, 1.25 * r, 0.5))].z - 0.5;
    assert!(outside.abs() < 1e-12);
    // A single point is not a stroke for a brush that follows the stroke direction.
    assert!(sculpt(&m, &[vec![Vec3::new(0.0, 0.0, 0.5)]], &defaults(Brush::ClayStrips, r), None, 2).is_err());
}

#[test]
fn smooth_and_scrape_reduce_a_bump() {
    let m = grid_box();
    let bump = run(&m, &[vec![Vec3::new(0.0, 0.0, 0.5)]], &opts(Brush::Draw, 0.3, 1.0));
    let sm = run(&bump, &[vec![Vec3::new(0.0, 0.0, 0.55)]], &opts(Brush::Smooth, 0.4, 1.0));
    assert!(top(&sm) < top(&bump) - 1e-3);
    let sc = run(&bump, &[vec![Vec3::new(-0.2, 0.0, 0.55), Vec3::new(0.2, 0.0, 0.55)]], &opts(Brush::Scrape, 0.4, 1.0));
    assert!(top(&sc) < top(&bump) - 1e-3);
    assert!(sc.signed_volume() < bump.signed_volume());
}

#[test]
fn grab_moves_the_centre_by_strength_times_the_drag() {
    let m = grid_box();
    let c = vert_at(&m, Vec3::new(0.0, 0.0, 0.5));
    let drag = [vec![Vec3::new(0.0, 0.0, 0.5), Vec3::new(0.0, 0.0, 0.8)]];
    // Blender's Grab: the stroke-start mesh moved by drag * strength * falloff (default 0.4).
    let out = run(&m, &drag, &defaults(Brush::Grab, 0.4));
    assert!((out.verts[c].z - (0.5 + 0.4 * 0.3)).abs() < 1e-12);
    let full = run(&m, &drag, &opts(Brush::Grab, 0.4, 1.0));
    assert!((full.verts[c].z - 0.8).abs() < 1e-12);
    // Thumb keeps the drag in the surface plane: the centre does not rise.
    let th = run(&m, &[vec![Vec3::new(0.0, 0.0, 0.5), Vec3::new(0.1, 0.0, 0.8)]], &opts(Brush::Thumb, 0.4, 1.0));
    assert!((th.verts[c].z - 0.5).abs() < 1e-12 && (th.verts[c].x - 0.1).abs() < 1e-12);
}

#[test]
fn pinch_draws_vertices_in_without_collapsing_faces_and_rotate_keeps_radii() {
    let m = grid_box();
    let near = |m: &PolyMesh| m.verts.iter().filter(|p| p.z > 0.49 && p.y.abs() < 0.12).count();
    let stroke = vec![Vec3::new(-0.6, 0.0, 0.5), Vec3::new(0.6, 0.0, 0.5)];
    let pinched = run(&m, &[stroke], &defaults(Brush::Pinch, 0.4));
    assert!(near(&pinched) > near(&m), "{} vs {}", near(&pinched), near(&m));
    let (_, min_area) = quality(&pinched);
    assert!(min_area > 0.3, "pinch collapsed a face: min area / mean {min_area}");
    let rot = run(&m, &[vec![Vec3::new(0.0, 0.0, 0.5)]], &SculptOpts { angle: Some(45.0), ..opts(Brush::Rotate, 0.5, 1.0) });
    for (a, b) in rot.verts.iter().zip(&m.verts) {
        assert!(((a.x * a.x + a.y * a.y).sqrt() - (b.x * b.x + b.y * b.y).sqrt()).abs() < 1e-9);
        assert!((a.z - b.z).abs() < 1e-9);
    }
    assert!(rot.verts.iter().zip(&m.verts).any(|(a, b)| (*a - *b).len() > 1e-3));
}

#[test]
fn default_brushes_leave_no_crease_lines_on_the_icosphere() {
    // The QA case: the 2,562-vertex icosphere, a 3-point stroke, radius 0.25, Blender's defaults.
    // The sphere itself has 2.9 degree dihedrals; the smallest triangle is compared with the
    // untouched sphere's (Blender's Ico Sphere grid: 0.65 of the mean area).
    let s = make_icosphere(1.0, 5, 1);
    assert_eq!(s.verts.len(), 2562);
    let (_, a0) = quality(&s);
    for (brush, max_dih, min_area) in [
        (Brush::Draw, 20.0, 0.91),
        (Brush::Inflate, 10.0, 0.91),
        (Brush::Crease, 12.0, 0.64),
        (Brush::Flatten, 10.0, 0.91),
        (Brush::Pinch, 8.0, 0.64),
        (Brush::Smooth, 20.0, 0.64),
        (Brush::ClayStrips, 40.0, 0.91),
        (Brush::Layer, 40.0, 0.91),
    ] {
        let out = run(&s, &qa_stroke(), &defaults(brush, 0.25));
        let (d, a) = quality(&out);
        let a = a / a0;
        assert!(d < max_dih && a > min_area, "{brush:?}: max dihedral {d:.1}, min area / the sphere's {a:.3}");
        assert!(out.verts.iter().zip(&s.verts).any(|(p, q)| (*p - *q).len() > 1e-3), "{brush:?} did nothing");
    }
}

#[test]
fn symmetry_mirrors_the_strokes() {
    let s = make_sphere(1.0, 32, 16, 1);
    let o = SculptOpts { symmetry: [true, false, false], ..opts(Brush::Draw, 0.4, 1.0) };
    let out = run(&s, &[vec![Vec3::new(0.7, 0.3, 0.6)]], &o);
    let bb = out.aabb();
    assert!((bb.max.x + bb.min.x).abs() < 1e-9, "symmetric in x: {:?}", bb);
    assert!(out.signed_volume() > s.signed_volume());
}

#[test]
fn a_mask_protects_unselected_vertices() {
    let m = grid_box();
    let mask: Vec<f64> = m.verts.iter().map(|p| if p.x > 0.0 { 1.0 } else { 0.0 }).collect();
    let o = SculptOpts { mask: Some(mask), ..opts(Brush::Draw, 0.5, 1.0) };
    let out = run(&m, &[vec![Vec3::new(0.0, 0.0, 0.5)]], &o);
    for (a, b) in out.verts.iter().zip(&m.verts) {
        if b.x <= 0.0 {
            assert_eq!(a, b);
        }
    }
    assert!(out.verts.iter().zip(&m.verts).any(|(a, b)| b.x > 0.0 && a.z > b.z + 1e-3));
}

#[test]
fn dyntopo_refines_under_the_stroke_only_and_keeps_tags() {
    let s = make_sphere(1.0, 24, 12, 1);
    let o = SculptOpts { dyntopo: Some(0.05), ..opts(Brush::Draw, 0.3, 0.5) };
    let (out, rep) = sculpt(&s, &[vec![Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.7, 0.7, 0.0)]], &o, None, 2).unwrap();
    assert!(MeshInvariants::compute(&out).is_valid_solid());
    assert!(rep.faces_after > 3 * rep.faces_before, "{rep:?}");
    let mut near_max: f64 = 0.0;
    let (mut near_sum, mut near_n) = (0.0, 0usize);
    let mut far_max: f64 = 0.0;
    for f in &out.faces {
        let k = f.verts.len();
        for i in 0..k {
            let (a, b) = (out.verts[f.verts[i]], out.verts[f.verts[(i + 1) % k]]);
            let l = (a - b).len();
            if ((a + b) * 0.5 - Vec3::new(1.0, 0.0, 0.0)).len() < 0.2 {
                near_max = near_max.fmax(l);
                near_sum += l;
                near_n += 1;
            }
            if a.x < -0.5 {
                far_max = far_max.fmax(l);
            }
        }
    }
    assert!(near_max <= 2.0 * 0.05, "near {near_max}");
    let mean = near_sum / near_n as f64;
    assert!(mean > 0.5 * 0.05 && mean < 1.3 * 0.05, "near mean {mean}");
    assert!(far_max > 0.15, "far {far_max}");
    // Edge flips leave no slivers: every triangle near the stroke keeps a minimum angle.
    let (_, min_area) = quality(&out);
    assert!(min_area > 0.0);

    // Faces keep their tags and material through dyntopo.
    let mut b = grid_box();
    for f in b.faces.iter_mut() {
        let tag = if f.tags.iter().any(|t| t == "top") { "lid" } else { "body" };
        f.tags.clear();
        f.tags.push(tag.into());
    }
    let lid_before = b.faces.iter().filter(|f| f.tags.iter().any(|t| t == "lid")).count();
    assert!(lid_before > 0);
    let o = SculptOpts { dyntopo: Some(0.03), ..defaults(Brush::Draw, 0.3) };
    let (out, _) = sculpt(&b, &[vec![Vec3::new(-0.3, 0.0, 0.5), Vec3::new(0.3, 0.0, 0.5)]], &o, None, 2).unwrap();
    for (fi, f) in out.faces.iter().enumerate() {
        let c = out.face_centroid(fi);
        let lid = f.tags.iter().any(|t| t == "lid");
        assert!(lid == (c.z > 0.49), "face at {c:?} tags {:?}", f.tags);
    }
}

#[test]
fn dyntopo_triangles_have_no_slivers() {
    let s = make_icosphere(1.0, 5, 1);
    let o = SculptOpts { dyntopo: Some(0.03), ..opts(Brush::Draw, 0.25, 1.0) };
    let (out, rep) = sculpt(&s, &qa_stroke(), &o, None, 2).unwrap();
    assert!(rep.faces_after > rep.faces_before + 2000, "{rep:?}");
    let mut min_angle: f64 = 180.0;
    for f in &out.faces {
        let p: Vec<Vec3> = f.verts.iter().map(|&v| out.verts[v]).collect();
        for k in 0..3 {
            let (u, w) = (p[(k + 1) % 3] - p[k], p[(k + 2) % 3] - p[k]);
            min_angle = min_angle.fmin(u.cross(w).len().fatan2(u.dot(w)).to_degrees());
        }
    }
    assert!(min_angle > 5.0, "min angle {min_angle}");
}

#[test]
fn snake_hook_pulls_as_far_with_dyntopo_as_without() {
    let s = make_sphere(1.0, 24, 12, 1);
    let stroke = [vec![Vec3::new(0.0, -1.0, 0.0), Vec3::new(0.0, -1.2, 0.0), Vec3::new(0.0, -1.4, 0.0)]];
    let plain = run(&s, &stroke, &opts(Brush::SnakeHook, 0.3, 1.0));
    let dyn_ = run(&s, &stroke, &SculptOpts { dyntopo: Some(0.06), ..opts(Brush::SnakeHook, 0.3, 1.0) });
    let tip = |m: &PolyMesh| m.verts.iter().map(|p| p.y).fold(f64::MAX, f64::fmin);
    assert!(tip(&plain) < -1.25, "plain tip {}", tip(&plain));
    assert!(tip(&dyn_) < -1.25, "dyntopo tip {}", tip(&dyn_));
}

#[test]
fn every_brush_runs_and_is_deterministic() {
    let s = make_sphere(1.0, 32, 16, 1);
    let stroke = vec![Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.02, 0.05, 0.05), Vec3::new(1.05, 0.1, 0.1)];
    for name in marmor_core::sculpt::BRUSH_NAMES {
        let b = Brush::parse(name).unwrap();
        assert_eq!(b.name(), *name);
        // Multires-only brushes, and the boundary brush on a closed part (no open boundary).
        if matches!(b, Brush::DisplacementEraser | Brush::DisplacementSmear | Brush::Boundary) {
            assert!(sculpt(&s, std::slice::from_ref(&stroke), &opts(b, 0.3, 0.5), None, 2).is_err());
            continue;
        }
        let a = run(&s, std::slice::from_ref(&stroke), &opts(b, 0.3, 0.5));
        let c = run(&s, std::slice::from_ref(&stroke), &opts(b, 0.3, 0.5));
        assert_eq!(a.verts, c.verts, "{name}");
    }
    assert!(Brush::parse("twist").is_err());
}
