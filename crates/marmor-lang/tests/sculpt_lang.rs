//! `sculpt(strokes, brush=, ...)` (parity backlog S2).

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n-> {e}"));
    s
}

fn err(src: &str) -> String {
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Pipe, src).expect_err(src)
}

fn part<'a>(s: &'a Scene, k: &str) -> &'a marmor_core::PolyMesh {
    let m = s.get_part(k).expect("test fixture is valid");
    let inv = MeshInvariants::compute(m);
    assert!(if m.surface { inv.is_valid_surface() } else { inv.is_valid_solid() }, "{k}");
    m
}

fn top(m: &marmor_core::PolyMesh) -> f64 {
    m.verts.iter().map(|p| p.z).fold(f64::MIN, f64::fmax)
}

/// `spacing=0`: a dab on every stroke point and no spacing attenuation, as Blender's scripted
/// stroke (one step per stroke item, overlap factor 1).
#[test]
fn spacing_zero_places_a_dab_per_point() {
    let s = run("base = box(2, 2, 1) | subdivide(4)\n\
                 a = base | sculpt([(0, 0, 0.5)], brush=\"draw\", radius=0.4, strength=0.8, spacing=0)\n\
                 b = base | sculpt([(-0.4, 0, 0.5), (0.4, 0, 0.5)], brush=\"draw\", radius=0.4, strength=0.8, spacing=0)\n\
                 c = base | sculpt([(-0.4, 0, 0.5), (0.4, 0, 0.5)], brush=\"draw\", radius=0.4, strength=0.8)");
    // One full dab: radius * strength^2.
    assert!((top(part(&s, "a")) - (0.5 + 0.4 * 0.64)).abs() < 1e-12);
    // Two dabs a radius from the middle leave it in place; the spaced stroke raises it.
    let mid = |k: &str| part(&s, k).verts.iter().filter(|p| p.x.abs() < 1e-9 && p.y.abs() < 1e-9 && p.z > 0.0).map(|p| p.z).fold(f64::MIN, f64::fmax);
    assert!((mid("b") - 0.5).abs() < 1e-12, "{}", mid("b"));
    assert!(mid("c") > 0.5 + 0.05, "{}", mid("c"));
}

#[test]
fn draw_dab_height_strokes_and_function_form() {
    let s = run("base = box(2, 2, 1) | subdivide(4)\n\
                 a = base | sculpt([(0, 0, 0.5)], brush=\"draw\", radius=0.4, strength=0.8)\n\
                 b = base | sculpt([(0, 0, 0.5)], brush=\"draw\", radius=0.4, strength=0.8, direction=\"subtract\")\n\
                 c = sculpt(base, [[(-0.5, 0, 0.5), (0.5, 0, 0.5)], [(0, -0.5, 0.5), (0, 0.5, 0.5)]], brush=\"clay_strips\", radius=0.2)\n\
                 d = base | sculpt([(0.5, 0.5, 0.6)], radius=0.3, symmetry=\"xy\")");
    // Blender's draw: radius * strength^2 * overlap (1/5 for the smooth falloff at 10% spacing).
    assert!((top(part(&s, "a")) - (0.5 + 0.4 * 0.64 * 0.2)).abs() < 1e-12);
    let b = part(&s, "b");
    let centre = b.verts.iter().find(|p| p.x.abs() < 1e-9 && p.y.abs() < 1e-9 && p.z > 0.0).unwrap();
    assert!((centre.z - (0.5 - 0.0512)).abs() < 1e-12, "{}", centre.z);
    assert!(part(&s, "c").signed_volume() > part(&s, "base").signed_volume());
    // Four mirrored bumps: symmetric in x and y.
    let d = part(&s, "d");
    let bb = d.aabb();
    assert!((bb.max.z - top(d)).abs() < 1e-12);
    let peaks: Vec<_> = d.verts.iter().filter(|p| p.z > 0.5 + 1e-6).collect();
    for p in &peaks {
        assert!(d.verts.iter().any(|q| (q.x + p.x).abs() < 1e-9 && (q.y - p.y).abs() < 1e-9 && (q.z - p.z).abs() < 1e-9));
        assert!(d.verts.iter().any(|q| (q.x - p.x).abs() < 1e-9 && (q.y + p.y).abs() < 1e-9 && (q.z - p.z).abs() < 1e-9));
    }
}

#[test]
fn brushes_masks_dyntopo_and_multires() {
    let s = run("ball = sphere(1)\n\
                 g = ball | sculpt([(1, 0, 0), (1.2, 0, 0)], brush=\"grab\", radius=0.4)\n\
                 m = ball | sculpt([(1, 0, 0)], brush=\"draw\", radius=0.6, strength=1, sel=\"z>0\")\n\
                 dt = ball | sculpt([(1, 0, 0), (0.7, 0.7, 0)], brush=\"draw\", radius=0.3, dyntopo=0.05)\n\
                 mr = ball | multires(2) | sculpt([(1, 0, 0)], brush=\"inflate\", radius=0.4, strength=1) | multires_level(0) | multires_level(2)\n\
                 er = ball | multires(1) | sculpt([(1, 0, 0)], radius=0.4, strength=1) | sculpt([(1, 0, 0)], brush=\"displacement_eraser\", radius=0.6, strength=1)\n\
                 plain = ball | multires(1)\n\
                 plain2 = ball | multires(2)");
    // Grab at Blender's default strength 0.4 moves the centre 0.4 of the drag.
    assert!((part(&s, "g").aabb().max.x - 1.08).abs() < 1e-9);
    let m = part(&s, "m");
    let ball = part(&s, "ball");
    assert!(m.verts.iter().zip(&ball.verts).all(|(a, b)| b.z > 0.0 || a == b), "the mask protects z <= 0");
    assert!(part(&s, "dt").faces.len() > 3 * ball.faces.len());
    // The inflate edit made at level 2 survives a trip to the cage.
    // (inflate: radius * strength^2 / 4 * overlap = 0.02 at the centre)
    let (mr, p2) = (part(&s, "mr").aabb().max.x, part(&s, "plain2").aabb().max.x);
    assert!(mr > p2 + 0.015, "{mr} vs {p2}");
    // The eraser brings the sculpted multires level back toward the smooth subdivision.
    let er = part(&s, "er");
    let plain = part(&s, "plain");
    assert!((er.aabb().max.x - plain.aabb().max.x).abs() < 0.02, "{} vs {}", er.aabb().max.x, plain.aabb().max.x);
}

#[test]
fn blender_defaults_and_layer_height() {
    // Defaults per brush (draw 0.5, clay strips 0.5 at 5% spacing, layer height 0.05).
    let s = run("base = box(2, 2, 1) | subdivide(4)\n\
                 d = base | sculpt([(0, 0, 0.5)], radius=0.4)\n\
                 l = base | sculpt([(-0.6, 0, 0.5), (0.6, 0, 0.5), (-0.6, 0, 0.5)], brush=\"layer\", radius=0.4)\n\
                 h = base | sculpt([(-0.6, 0, 0.5), (0.6, 0, 0.5), (-0.6, 0, 0.5)], brush=\"layer\", radius=0.4, height=0.1)\n\
                 dt = icosphere(1, subdivs=5) | sculpt([(-0.5,-0.6,0.62), (0,-0.75,0.66), (0.5,-0.6,0.62)], radius=0.25, strength=1, dyntopo=0.03)");
    assert!((top(part(&s, "d")) - 0.52).abs() < 1e-12);
    assert!((top(part(&s, "l")) - 0.55).abs() < 1e-3, "{}", top(part(&s, "l")));
    assert!((top(part(&s, "h")) - 0.6).abs() < 2e-3, "{}", top(part(&s, "h")));
    assert!(part(&s, "dt").faces.len() > 7000);
}

#[test]
fn stored_sculpt_mask_freezes_vertices() {
    // Blender's mask: 1 = frozen, so the brush uses the inverted weight.
    let s = run("a = sphere(1) | sculpt_mask(\"z>0\", 1)\n\
                 b = a | sculpt([(1, 0, 0)], radius=0.6, strength=1, vgroup=\"sculpt_mask\", invert_vgroup=true)");
    let (a, b) = (part(&s, "a"), part(&s, "b"));
    let mut moved_below = 0;
    for (p, q) in a.verts.iter().zip(&b.verts) {
        if p.z > 1e-9 {
            assert!((*p - *q).len() < 1e-12, "masked vertex moved: {p:?} -> {q:?}");
        } else if (*p - *q).len() > 1e-3 {
            moved_below += 1;
        }
    }
    assert!(moved_below > 5, "{moved_below}");
    assert!(err("a = sphere(1) | sculpt_mask(\"z>0\", 1) | sculpt([(1,0,0)], vgroup=\"sculpt_mask\", dyntopo=0.05)").contains("vertex count"));
}

#[test]
fn sculpt_usage_errors() {
    assert!(err("a = sphere(1) | sculpt()").contains("needs strokes"));
    assert!(err("a = sphere(1) | sculpt([(1,0,0)], brush=\"twist\")").contains("unknown brush"));
    assert!(err("a = sphere(1) | sculpt([(1,0,0)], strength=3)").contains("strength"));
    assert!(err("a = sphere(1) | sculpt([(1,0,0)], radius=0)").contains("radius"));
    assert!(err("a = sphere(1) | sculpt([(1,0,0)], direction=\"up\")").contains("direction"));
    assert!(err("a = sphere(1) | sculpt([(1,0,0)], symmetry=\"w\")").contains("symmetry"));
    assert!(err("a = sphere(1) | sculpt([(1,0,0)], brush=\"rotate\", dyntopo=0.05)").contains("dyntopo"));
    assert!(err("a = sphere(1) | sculpt([(1,0,0)], brush=\"mask\", dyntopo=0.05)").contains("dyntopo"));
    assert!(err("a = sphere(1) | sculpt([(1,0,0)], brush=\"displacement_eraser\")").contains("multires"));
    assert!(err("a = sphere(1) | sculpt([(1,0,0)], falloff=\"bumpy\")").contains("falloff"));
    assert!(err("a = sphere(1) | sculpt([(1,0,0), (-1.5,0,0)], brush=\"grab\", radius=0.5, strength=1)").contains("sculpt"));
    assert!(err("a = sphere(1) | sculpt([(1,0,0)], brush=\"clay_strips\")").contains("two points"));
    assert!(err("a = sphere(1) | sculpt([(1,0,0)], spacing=0.005)").contains("or 0 (a dab per stroke point"));
    assert!(err("a = sphere(1) | sculpt([(1,0,0)], spacing=-1)").contains("spacing"));
    // A level-0 multires snapshot must not leak into a plain copy of the same base.
    assert!(err("ball = sphere(1)\nm = ball | multires(2) | multires_level(0)\nq = ball | multires_level(1)").contains("no multires stack"));
}

#[test]
fn pose_brush_options_and_determinism() {
    let src = "base = cyl(0.5, 4) | subdivide(2)\n\
               r = base | sculpt([(0.5, 0, 1.4), (1.1, 0, 1.4)], brush=\"pose\", radius=1.0)\n\
               t = base | sculpt([(0.5, 0, 1.4)], brush=\"pose\", deform=\"twist\", angle=20, radius=0.6)\n\
               s = base | sculpt([(0.5, 0, 1.4), (0.5, 0, 1.7)], brush=\"pose\", deform=\"scale\", radius=1.0, lock_rotation=true)\n\
               m = base | sculpt([(0.5, 0, 1.4), (0.5, 0, 1.6)], brush=\"pose\", direction=\"subtract\", deform=\"scale\", radius=1.0)\n\
               q = base | sculpt([(0.5, 0, 1.4), (0.8, 0, 1.4), (1.1, 0, 1.2)], brush=\"pose\", ik_segments=3, anchored=false, smooth_iterations=2, offset=0.2, radius=0.5)\n\
               w = base | sculpt([(0.5, 0, 1.4), (0.5, 0, 1.8)], brush=\"pose\", deform=\"squash_stretch\", radius=1.0)";
    let s = run(src);
    let base = part(&s, "base");
    for k in ["r", "t", "s", "m", "q", "w"] {
        let m = part(&s, k);
        assert_eq!(m.verts.len(), base.verts.len(), "{k}");
        let moved = m.verts.iter().zip(&base.verts).filter(|(a, b)| (**a - **b).len() > 1e-9).count();
        assert!(moved > 0, "{k} moved nothing");
        // The far end of the cylinder moves less than the end under the stroke (the segment weights
        // are smoothed over the coarse 1-unit rows, so they reach it, as in Blender).
        let far = m.verts.iter().zip(&base.verts).filter(|(_, b)| b.z < -1.5).map(|(a, b)| (*a - *b).len()).fold(0.0, f64::fmax);
        let near = m.verts.iter().zip(&base.verts).filter(|(_, b)| b.z > 1.5).map(|(a, b)| (*a - *b).len()).fold(0.0, f64::fmax);
        assert!(k == "q" || far < 0.5 * near, "{k}: far end moved {far}, near end {near}"); // q: not anchored
    }
    // Rotate follows the drag (+x); translate (subtract on scale) moves by strength * drag.
    assert!(part(&s, "r").aabb().max.x > base.aabb().max.x + 0.05);
    assert!(part(&s, "m").aabb().max.z > base.aabb().max.z + 0.05);
    // Bit-identical on a second run.
    let s2 = run(src);
    for k in ["r", "t", "s", "m", "q", "w"] {
        let bits = |m: &marmor_core::PolyMesh| m.verts.iter().flat_map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]).collect::<Vec<u64>>();
        assert_eq!(bits(part(&s, k)), bits(part(&s2, k)), "{k}");
    }
    assert!(err("a = cyl(0.5, 4) | sculpt([(0.5,0,1)], brush=\"pose\", deform=\"twist\")").contains("angle="));
    assert!(err("a = cyl(0.5, 4) | sculpt([(0.5,0,1)], brush=\"pose\", ik_segments=0)").contains("ik_segments"));
    assert!(err("a = cyl(0.5, 4) | sculpt([(0.5,0,1)], brush=\"pose\", deform=\"bend\")").contains("pose deform"));
    assert!(err("a = cyl(0.5, 4) | sculpt([(0.5,0,1)], brush=\"pose\", origin=\"bones\")").contains("pose origin"));
    assert!(err("a = cyl(0.5, 4) | sculpt([(0.5,0,1)], brush=\"draw\", ik_segments=2)").contains("brush=\"pose\""));
    assert!(err("a = cyl(0.5, 4) | sculpt([(0.5,0,1)], brush=\"pose\", dyntopo=0.1)").contains("dyntopo"));
}

#[test]
fn boundary_brush_options_and_determinism() {
    // A 2 x 2 grid in XY; the strokes start near its +X edge and drag out (+X): bend and twist turn
    // the edge by the drag away from the boundary's pivot (in the surface), as in Blender.
    let src = "base = grid(2, 2, nx=16, ny=16)\n\
               b = base | sculpt([(0.95, 0, 0), (1.25, 0, 0)], brush=\"boundary\", radius=0.5)\n\
               e = base | sculpt([(0.95, 0, 0), (1.25, 0, 0)], brush=\"boundary\", deform=\"expand\", radius=0.5)\n\
               i = base | sculpt([(0.95, 0, 0), (1.2, 0, 0)], brush=\"boundary\", deform=\"inflate\", radius=0.5)\n\
               g = base | sculpt([(0.95, 0, 0), (0.95, 0.2, 0.3)], brush=\"boundary\", deform=\"grab\", boundary_falloff=\"radius\", radius=0.5)\n\
               t = base | sculpt([(0.95, 0, 0), (1.25, 0, 0)], brush=\"boundary\", deform=\"twist\", radius=0.5)\n\
               s = base | sculpt([(0.95, 0, 0), (0.95, 0, 0.4)], brush=\"boundary\", deform=\"smooth\", offset=0.5, radius=0.5)";
    let s = run(src);
    let base = part(&s, "base");
    for k in ["b", "e", "i", "g", "t"] {
        let m = part(&s, k);
        assert_eq!(m.verts.len(), base.verts.len(), "{k}");
        let moved = m.verts.iter().zip(&base.verts).filter(|(a, b)| (**a - **b).len() > 1e-9).count();
        assert!(moved > 0, "{k} moved nothing");
        // The far (-X) half of the grid stays.
        for (a, b) in m.verts.iter().zip(&base.verts) {
            if b.x < -0.1 {
                assert!((*a - *b).len() < 1e-12, "{k}: {b:?} moved {}", (*a - *b).len());
            }
        }
    }
    // Bend lifts the edge out of the plane; expand pushes it out along +X.
    let bb = part(&s, "b").aabb();
    assert!(bb.max.z.fmax(-bb.min.z) > 0.05);
    assert!(part(&s, "e").aabb().max.x > base.aabb().max.x + 0.02);
    let s2 = run(src);
    for k in ["b", "e", "i", "g", "t", "s"] {
        let bits = |m: &marmor_core::PolyMesh| m.verts.iter().flat_map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]).collect::<Vec<u64>>();
        assert_eq!(bits(part(&s, k)), bits(part(&s2, k)), "{k}");
    }
    assert!(err("a = grid(2, 2, nx=8) | sculpt([(0.95,0,0)], brush=\"boundary\", deform=\"rotate\")").contains("boundary deform"));
    assert!(err("a = grid(2, 2, nx=8) | sculpt([(0.95,0,0)], brush=\"boundary\", boundary_falloff=\"far\")").contains("boundary falloff"));
    assert!(err("a = grid(2, 2, nx=8) | sculpt([(0.95,0,0)], brush=\"boundary\", ik_segments=2)").contains("brush=\"pose\""));
    assert!(err("a = grid(2, 2, nx=8) | sculpt([(0.95,0,0)], brush=\"draw\", boundary_falloff=\"loop\")").contains("brush=\"boundary\""));
    assert!(err("a = grid(2, 2, nx=8) | sculpt([(0.95,0,0)], brush=\"draw\", deform=\"bend\")").contains("brush=\"boundary\""));
    assert!(err("a = sphere(1) | sculpt([(1,0,0)], brush=\"boundary\", radius=0.3)").contains("open boundary"));
}

#[test]
fn cloth_brush_options_and_determinism() {
    // A 2 x 2 grid in XY; each stroke starts at the centre and runs 6 steps across it.
    let path = |dx: f64, dy: f64| (0..=6).map(|k| format!("({:.3}, {:.3}, 0)", dx * k as f64 / 6.0, dy * k as f64 / 6.0)).collect::<Vec<_>>().join(", ");
    let p = path(0.5, 0.2);
    let src = format!(
        "base = grid(2, 2, nx=20, ny=20)\n\
         d = base | sculpt([{p}], brush=\"cloth\", radius=0.4)\n\
         u = base | sculpt([{p}], brush=\"cloth\", deform=\"push\", radius=0.4)\n\
         i = base | sculpt([{p}], brush=\"cloth\", deform=\"inflate\", radius=0.4, softbody=0.5)\n\
         g = base | sculpt([{p}], brush=\"cloth\", deform=\"grab\", radius=0.4, simulation_area=\"global\")\n\
         e = base | sculpt([{p}], brush=\"cloth\", deform=\"expand\", direction=\"subtract\", radius=0.4)\n\
         s = base | sculpt([{p}], brush=\"cloth\", deform=\"snake_hook\", radius=0.4, mass=0.5, damping=0.1)\n\
         l = base | sculpt([{p}], brush=\"cloth\", deform=\"pinch_perpendicular\", radius=0.4, simulation_area=\"local\", sim_limit=1, pin_boundary=true)\n\
         q = base | sculpt([{p}], brush=\"cloth\", deform=\"pinch_point\", force_falloff=\"plane\", radius=0.4, sim_falloff=0.5)"
    );
    let s = run(&src);
    let base = part(&s, "base");
    let keys = ["d", "u", "i", "g", "e", "s", "l", "q"];
    for k in keys {
        let m = part(&s, k);
        assert_eq!(m.verts.len(), base.verts.len(), "{k}");
        let moved = m.verts.iter().zip(&base.verts).filter(|(a, b)| (**a - **b).len() > 1e-9).count();
        assert!(moved > 0, "{k} moved nothing");
    }
    // Push moves the surface against its normal (+Z), inflate along it.
    assert!(part(&s, "u").aabb().min.z < -0.01);
    assert!(part(&s, "i").aabb().max.z > 0.01);
    // A local area with sim_limit=1 leaves the far corner alone.
    let l = part(&s, "l");
    for (a, b) in l.verts.iter().zip(&base.verts) {
        if b.x < -0.9 && b.y < -0.9 {
            assert!((*a - *b).len() < 1e-12, "{b:?} moved");
        }
    }
    let s2 = run(&src);
    for k in keys {
        let bits = |m: &marmor_core::PolyMesh| m.verts.iter().flat_map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]).collect::<Vec<u64>>();
        assert_eq!(bits(part(&s, k)), bits(part(&s2, k)), "{k}");
    }
    let e = |extra: &str| err(&format!("a = grid(2, 2, nx=8) | sculpt([(0,0,0), (0.2,0,0)], brush=\"cloth\"{extra})"));
    assert!(e(", deform=\"bend\"").contains("cloth deform"));
    assert!(e(", simulation_area=\"room\"").contains("simulation area"));
    assert!(e(", force_falloff=\"cone\"").contains("force falloff"));
    assert!(e(", damping=0").contains("damping"));
    assert!(e(", mass=5").contains("mass"));
    assert!(e(", offset=1").contains("brush=\"pose\""));
    assert!(e(", dyntopo=0.1").contains("dyntopo"));
    assert!(err("a = grid(2, 2, nx=8) | sculpt([(0,0,0)], brush=\"draw\", damping=0.5)").contains("brush=\"cloth\""));
}

#[test]
fn pen_pressure_points_curves_and_options() {
    // A fourth number on a point is its pen pressure: half pressure is half of Blender's draw
    // strength (Strength Pressure is on for Essentials Draw); pressure_strength=false ignores it.
    let s = run("base = box(2, 2, 1) | subdivide(4)\n\
                 full = base | sculpt([(0, 0, 0.5)], radius=0.4, strength=0.8)\n\
                 half = base | sculpt([(0, 0, 0.5, 0.5)], radius=0.4, strength=0.8)\n\
                 off = base | sculpt([(0, 0, 0.5, 0.5)], radius=0.4, strength=0.8, pressure_strength=false)\n\
                 small = base | sculpt([(0, 0, 0.5, 0.5)], radius=0.4, strength=0.8, pressure_size=true, pressure_strength=false)\n\
                 curved = base | sculpt([(0, 0, 0.5, 0.5)], radius=0.4, strength=0.8, strength_curve=[(0, 0), (0.5, 0.2, \"vector\"), (1, 1)])\n\
                 ramp = base | sculpt([(-0.5, 0, 0.5, 0.2), (0.5, 0, 0.5, 1)], radius=0.3, brush=\"layer\", pressure_hardness=\"invert\")");
    let lift = |k: &str| top(part(&s, k)) - 0.5;
    assert!((lift("half") - lift("full") * 0.5).abs() < 1e-12, "{} {}", lift("half"), lift("full"));
    assert!((lift("off") - lift("full")).abs() < 1e-12);
    // Size pressure: a smaller dab, the same peak.
    let moved = |k: &str| part(&s, k).verts.iter().zip(&part(&s, "base").verts).filter(|(a, b)| (**a - **b).len() > 0.0).count();
    assert!(moved("small") < moved("off"), "{} {}", moved("small"), moved("off"));
    assert!((lift("curved") - lift("full") * 0.2).abs() < 1e-6, "{} {}", lift("curved"), lift("full"));
    assert!(lift("ramp") > 0.0);
    // Deterministic.
    let again = run("base = box(2, 2, 1) | subdivide(4)\n\
                     ramp = base | sculpt([(-0.5, 0, 0.5, 0.2), (0.5, 0, 0.5, 1)], radius=0.3, brush=\"layer\", pressure_hardness=\"invert\")");
    assert_eq!(part(&s, "ramp").verts, part(&again, "ramp").verts);
    // Usage errors.
    for (src, want) in [
        ("p = box(2, 2, 1) | sculpt([(0, 0, 0.5, 1.5)])", "pressure must be 0..1"),
        ("p = box(2, 2, 1) | sculpt([(0, 0, 0.5)], brush=\"grab\", pressure_size=true)", "grab tools"),
        ("p = box(2, 2, 1) | sculpt([(0, 0, 0.5)], pressure_offset=true)", "plane offset"),
        ("p = box(2, 2, 1) | sculpt([(0, 0, 0.5)], strength_curve=[(0, 0)])", "at least two points"),
        ("p = box(2, 2, 1) | sculpt([(0, 0, 0.5)], strength_curve=[(0, 0), (1, 2)])", "0..1"),
        ("p = box(2, 2, 1) | sculpt([(0, 0, 0.5)], size_curve_extend=\"horizontal\")", "goes with size_curve"),
        ("p = box(2, 2, 1) | sculpt([(0, 0, 0.5)], pressure_hardness=\"maybe\")", "pressure_hardness"),
    ] {
        let e = err(src);
        assert!(e.contains(want), "{src}: {e}");
    }
}

/// A stroke finds the surface and the vertices round it as the strokes before it left them:
/// several strokes in one call give what one call a stroke gives.
#[test]
fn strokes_in_one_call_build_on_each_other() {
    let strokes: Vec<String> = (0..14)
        .map(|i| {
            let a = 0.45 * f64::from(i);
            let p = |k: f64| format!("({:.4},{:.4},{:.4})", (a + k).fcos() * 0.9, (a + k).fsin() * 0.9, -0.5 + 0.08 * f64::from(i) + 0.2 * k);
            format!("[{},{},{}]", p(0.0), p(0.3), p(0.6))
        })
        .collect();
    for (brush, extra) in [("draw", ""), ("draw_sharp", ", direction=\"subtract\""), ("inflate", ""), ("smooth", ""), ("clay_strips", ""), ("draw", ", symmetry=\"x\"")] {
        let one = |s: &str| format!(" | sculpt([{s}], brush=\"{brush}\", radius=0.2, strength=0.4{extra})");
        let base = "= box(1.6, 1.6, 1.6) | subsurf(5)";
        let s = run(&format!("a {base}{}\nb {base}{}", one(&strokes.join(",")), strokes.iter().map(|x| one(x)).collect::<String>()));
        let (a, b) = (part(&s, "a"), part(&s, "b"));
        assert_eq!(a.verts.len(), b.verts.len(), "{brush}{extra}");
        let far = a.verts.iter().zip(&b.verts).map(|(p, q)| (*p - *q).len()).fold(0.0, f64::fmax);
        assert!(far < 1e-9, "{brush}{extra}: {far}");
        assert!(a.verts.iter().zip(&part(&run(&format!("c {base}")), "c").verts).any(|(p, q)| (*p - *q).len() > 0.01), "{brush}{extra} did nothing");
    }
}

/// Many strokes on a fine surface: the work goes by what a dab touches, not by the whole surface.
#[test]
fn many_small_strokes_on_a_fine_surface() {
    let strokes: Vec<String> = (0..600)
        .map(|i| {
            let (a, z) = (0.7 * f64::from(i), -0.95 + 1.9 * f64::from(i) / 600.0);
            let r = (1.0 - z * z).sqrt();
            format!("[({:.4},{:.4},{:.4}),({:.4},{:.4},{:.4})]", r * a.fcos(), r * a.fsin(), z, r * (a + 0.1).fcos(), r * (a + 0.1).fsin(), z)
        })
        .collect();
    let s = run(&format!("a = icosphere(1, subdivs=6) | sculpt([{}], brush=\"draw\", radius=0.05, strength=0.5)", strokes.join(",")));
    let m = part(&s, "a");
    let up = m.verts.iter().filter(|p| p.len() > 1.002).count();
    assert!(up > 2000 && m.verts.iter().all(|p| p.len() > 0.99 && p.len() < 1.08), "{up}");
}
