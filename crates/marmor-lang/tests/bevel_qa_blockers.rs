//! Bevels the Blender comparison flagged: the width on a boolean-cut plate and a boss union is
//! limited by real clearance, not by the boolean's short fan edges on the caps; and both rims of
//! an inset panel on a curved hull bevel at full width into a clean band (no near-zero faces, no
//! folds).

use marmor_core::fmath::Fmath;
use marmor_core::boolean::has_self_intersections;
use marmor_core::invariants::MeshInvariants;
use marmor_core::mesh::PolyMesh;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> (Scene, Vec<String>) {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n-> {e}"));
    assert!(obs.ok, "{src}");
    (s, obs.warnings)
}

fn solid(m: &PolyMesh) -> f64 {
    let inv = MeshInvariants::compute(m);
    assert!(inv.is_valid_solid() && inv.components == 1, "{inv:?}");
    assert!(!has_self_intersections(m), "self-intersecting");
    inv.signed_volume
}

/// Smallest face area and largest angle between neighbouring faces (degrees).
fn quality(m: &PolyMesh) -> (f64, f64) {
    let mut owner = std::collections::HashMap::new();
    for (fi, f) in m.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            owner.insert((f.verts[i], f.verts[(i + 1) % k]), fi);
        }
    }
    let mut worst = 0.0f64;
    for (&(a, b), &f) in &owner {
        if let Some(&g) = owner.get(&(b, a)) {
            let (n, o) = (m.face_normal(f).normalized(), m.face_normal(g).normalized());
            worst = worst.fmax(n.dot(o).clamp(-1.0, 1.0).facos().to_degrees());
        }
    }
    let smallest = (0..m.faces.len()).map(|f| m.face_area(f)).fold(f64::INFINITY, f64::fmin);
    (smallest, worst)
}

#[test]
fn boolean_plate_and_boss_bevel_at_full_width() {
    // Blender's volumes for the same bevels (width 0.05, two segments, every sharp edge).
    for (src, blender) in [
        ("b = box(2,2,0.5) | cut(cyl(0.4,1)) | bevel(\"sharp\", 0.05, segs=2)", 1.733594),
        ("b = box(2,2,0.5) | cut(cyl(0.4,1)) | bevel(\"sharp and convex\", 0.05, segs=2)", 1.733594),
        ("b = box(2,2,1) | add(cyl(0.4,1), at=(0,0,0.5)) | bevel(\"sharp\", 0.05, segs=2)", 4.23548),
    ] {
        let (s, warnings) = run(src);
        assert!(warnings.iter().all(|w| !w.contains("clamped")), "{src}: {warnings:?}");
        let v = solid(s.get_part("b").unwrap());
        assert!((v - blender).abs() <= 0.01 * blender, "{src}: volume {v} against Blender's {blender}");
    }
    // A finer hole keeps the width too.
    let (_, warnings) = run("b = box(2,2,0.5) | cut(cyl(0.4,1,segs=64)) | bevel(\"sharp\", 0.05, segs=2)");
    assert!(warnings.iter().all(|w| !w.contains("clamped")), "{warnings:?}");
}

#[test]
fn hull_panel_rims_bevel_cleanly() {
    // Sunk and proud plates on a hull: the inset's inner and outer rims, and an extruded plate's
    // top rim and foot, bevel and fillet at full width into a clean band.
    // rings=24: the hull was tuned on the pre-2026-12-12 default ring count (segs / 2).
    let hull = "h0 = sphere(1, segs=48, rings=24) | scale(3,1,1) | imprint([(-1,-0.4),(1,-0.4),(1,0.4),(-1,0.4)], dir=\"top\", tag=\"panel\")";
    let inner = "boundary(tag:inner)";
    let rim = "boundary(tag:rim)";
    let top = "boundary(tag:cap)";
    let foot = "boundary(tag:wall) and not boundary(tag:cap)";
    for (plate, rims) in [
        ("inset(\"tag:panel\", 0.05, depth=-0.03)", [inner, rim]),
        ("inset(\"tag:panel\", 0.05, depth=0.03)", [inner, rim]),
        ("extrude(\"tag:panel\", 0.03)", [top, foot]),
    ] {
        let base = format!("{hull} | {plate}\n");
        let (s0, _) = run(&base);
        let (a0, _) = quality(s0.get_part("h0").unwrap());
        assert!(a0 > 1e-7, "{plate} leaves a face of area {a0}");
        for r in rims {
            for op in [format!("bevel(\"{r}\", 0.01, segs=2)"), format!("fillet(0.01, edges=\"{r}\", segs=2)")] {
                let src = format!("{base}h = h0 | {op}");
                let t = std::time::Instant::now();
                let (s, warnings) = run(&src);
                let ms = t.elapsed().as_millis();
                assert!(warnings.iter().all(|w| !w.contains("clamped")), "{src}: {warnings:?}");
                let m = s.get_part("h").unwrap();
                solid(m);
                let (smallest, fold) = quality(m);
                assert!(smallest > 1e-7, "{src}: a face of area {smallest}");
                assert!(fold < 120.0, "{src}: faces fold by {fold:.1} deg");
                eprintln!("{plate} | {op}: {} faces, {ms} ms", m.faces.len());
            }
        }
    }
}

#[test]
fn profile_shape_spaces_points_and_rounds_corners_like_blender() {
    // Blender 5.1 Bevel modifier on a 2 m cube, width 0.3, all edges (volume, quads).
    for (segs, prof, want) in [(4, 0.9, 7.943747), (4, 0.3, 7.170798), (4, 0.15, 6.82171), (6, 0.9, 7.960451), (2, 0.7, 7.669616), (5, 0.9, 7.941609)] {
        let (s, warns) = run(&format!("b = box(2, 2, 2) | bevel(\"all\", 0.3, segs={segs}, profile={prof})"));
        assert!(warns.is_empty(), "{warns:?}");
        let v = solid(s.get_part("b").unwrap());
        // Even segment counts follow Blender's spacing and corner; odd ones space the middle
        // chord a little differently (Blender's is shorter).
        let tol = if segs % 2 == 0 { 1e-3 } else { 5e-3 };
        assert!((v - want).abs() < tol * want, "segs {segs} profile {prof}: {v} vs Blender {want}");
    }
    let (s, _) = run("b = box(2, 2, 2) | bevel(\"all\", 0.3, segs=4, profile=0.9)");
    let b = s.get_part("b").unwrap();
    assert_eq!(b.faces.len(), 150);
    assert!((solid(b) - 7.943747).abs() < 1e-5);
}

#[test]
fn percent_width_is_taken_per_side_from_the_adjacent_edges() {
    // Blender: box 2 x 3 x 1, bevel 20 percent, 2 segments -> 5.25774 (one offset per edge gave 4.913).
    let (s, warns) = run("b = box(2, 3, 1) | bevel(\"all\", 20, segs=2, mode=\"percent\")");
    assert!(warns.is_empty(), "{warns:?}");
    let v = solid(s.get_part("b").unwrap());
    assert!((v - 5.25774).abs() < 0.005 * 5.25774, "{v}");
}

const FOOT: &str = "loft([(0,[(-55,0), (55,0), (55,80), (-55,80)]), (40.0,[(-55,0), (55,0), (55,80), (-55,80)]), (105,[(-30,0), (30,0), (30,22), (-30,22)])], exact=true)";

/// Largest distance from a vertex's mirror image (`axis` 0 = x, 1 = y) to the nearest vertex.
/// Largest distance from a vertex of `a` to `b` mirrored across x (axis 0) or y (axis 1), both ways.
fn mirror_error(a: &PolyMesh, b: &PolyMesh, axis: usize) -> f64 {
    let flip = |q: &marmor_core::math::Vec3| if axis == 0 { (-q.x, q.y, q.z) } else { (q.x, -q.y, q.z) };
    let one = |x: &PolyMesh, y: &PolyMesh, fx: bool| {
        let mut worst = 0.0f64;
        for q in &x.verts {
            let r = if fx { flip(q) } else { (q.x, q.y, q.z) };
            let d = y.verts.iter().map(|o| {
                let o = if fx { (o.x, o.y, o.z) } else { flip(o) };
                ((o.0 - r.0).powi(2) + (o.1 - r.1).powi(2) + (o.2 - r.2).powi(2)).sqrt()
            });
            worst = worst.fmax(d.fold(f64::MAX, f64::fmin));
        }
        worst
    };
    one(a, b, true).fmax(one(b, a, false))
}

/// (part script, box lower corner, box upper corner, mirror checked across x / y)
type Case = (String, [f64; 3], [f64; 3], [bool; 2]);

#[test]
fn convex_bevel_stays_inside_the_unbevelled_part() {
    // `corner_rule="inside"`. A slot cut into a block's top leaves three-edge corners whose offsets
    // the loop-slide evening skews on one side. Blender's `tri_corner_test` (the default rule)
    // compares only the left offsets, maps such a corner from the cube corner anyway and bulges out
    // of the part on one side of this symmetric block (Blender 5.1 at width 3, a slot 4 wide along
    // y: 0.026 / 0.172 / 0.187 / 0.177 at 2-5 segments; up to 0.2 over the sweep below; none along
    // x). The inside rule requires both sides and fills those corners with the general patch: a
    // convex-only bevel with a round or flatter profile stays inside the unbevelled part's box, and
    // a mirror-symmetric part gives a mirror-symmetric result. (With a fuller profile Blender's
    // corner can leave the box too; Marmor follows it.)
    //
    // Mirror: the boolean's top face is not split symmetrically (a bridge quad at one slot end),
    // so the result is compared with the bevel of the MIRRORED input, mirrored back (the same
    // mesh seen from the other side): slots 2 to 20 wide along x and y, 3 and 6 deep, 1 to 5
    // segments, never a chain left sharp in one orientation only. The clamp narrows the rebuild
    // (one width for the selection, as Blender's) before any fallback can take the full width.
    // At 5 segments the grid's interpolation is chiral, as Blender's (its cube corner by
    // 0.0076, its slots by 0.04 to 0.34 at 2-5 segments on these parts): within 0.015 there.
    let mut cases: Vec<Case> = Vec::new();
    for depth in [6, 12] {
        for w in [2, 4, 6, 8, 12, 20] {
            for along_x in [true, false] {
                let cutter = if along_x { format!("box(30,{w},{depth},at=(0,0,20))") } else { format!("box({w},20,{depth},at=(0,0,20))") };
                cases.push((format!("box(40,30,20,z0=0) | cut({cutter})"), [-20.0, -15.0, 0.0], [20.0, 15.0, 20.0], [true, true]));
            }
        }
    }
    cases.push(("box(40,30,20,z0=0)".into(), [-20.0, -15.0, 0.0], [20.0, 15.0, 20.0], [true, true]));
    cases.push((FOOT.into(), [-55.0, 0.0, 0.0], [55.0, 80.0, 105.0], [true, false]));
    for segs in 1..=5 {
        for profile in [0.5, 0.3] {
            if segs == 1 && profile != 0.5 {
                continue;
            }
            for (base, lo, hi, mirrored) in &cases {
                let src = format!("p = {base} | bevel(\"convex\", 3, segs={segs}, profile={profile}, corner_rule=\"inside\")");
                let (s, warn) = run(&src);
                assert!(!warn.iter().any(|w| w.contains("left sharp")), "{src}: {warn:?}");
                let m = s.get_part("p").unwrap();
                solid(m);
                for q in &m.verts {
                    let inside = [q.x, q.y, q.z].iter().zip(lo.iter().zip(hi)).all(|(c, (l, h))| (l - 1e-9..=h + 1e-9).contains(c));
                    assert!(inside, "{src}: vertex {q:?} outside the unbevelled box");
                }
                for axis in 0..2 {
                    if mirrored[axis] {
                        let src_m = format!("p = {base} | scale({}) | bevel(\"convex\", 3, segs={segs}, profile={profile}, corner_rule=\"inside\")", ["-1,1,1", "1,-1,1"][axis]);
                        let (sm, warn_m) = run(&src_m);
                        assert!(!warn_m.iter().any(|w| w.contains("left sharp")), "{src_m}: {warn_m:?}");
                        let e = mirror_error(m, sm.get_part("p").unwrap(), axis);
                        let tol = if segs == 5 { 0.015 } else { 1e-6 };
                        assert!(e <= tol, "{src}: mirror error {e} across {}", ["x", "y"][axis]);
                    }
                }
            }
        }
    }
}

#[test]
fn dispenser_plates_bevel_like_blender_and_mirror_with_the_inside_rule() {
    // The dispenser's side plates as they enter their bevel (fixtures/bevel_clamp/plate_l.obj and
    // plate_r.obj, exact mirror images across x; five slanted pockets joined by flat edges in the
    // outer face). Default rule: Blender 5.1's points on each file (bevel 1.5 on the convex edges,
    // 1 to 3 segments), and Blender's own asymmetry: the loop of slid corners round the top pocket
    // has one corner that does not slide, and Blender's offset evening stops that chain one corner
    // short, at a corner that depends on the walking direction (1.05 between the plates).
    // `corner_rule="inside"` closes that chain: each plate's mirror image across x and y bevels to
    // the mirror image of its bevel.
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bevel_clamp");
    let text = std::fs::read_to_string(dir.join("blender_plates.txt")).expect("fixture");
    let mut cases: Vec<(String, usize, Vec<marmor_core::math::Vec3>)> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("case ") {
            let p: Vec<&str> = rest.split('|').collect();
            cases.push((p[1].into(), p[2].parse().expect("segs"), Vec::new()));
        } else if let Some(rest) = line.strip_prefix("v ") {
            let c: Vec<f64> = rest.split_whitespace().map(|x| x.parse().expect("coord")).collect();
            cases.last_mut().expect("case").2.push(marmor_core::math::Vec3::new(c[0], c[1], c[2]));
        }
    }
    assert_eq!(cases.len(), 6);
    let path = |f: &str| dir.join(f).to_string_lossy().replace('\\', "/");
    for (file, segs, bl) in &cases {
        let (s, _) = run(&format!("p = load(\"{}\") | bevel(\"convex\", 1.5, segs={segs})", path(file)));
        let m = s.get_part("p").unwrap();
        solid(m);
        let d = hausdorff(&m.verts, bl);
        assert!(m.verts.len() == bl.len() && d < 1e-4, "{file} segs {segs}: V {} / {}, {d:.2e} off Blender", m.verts.len(), bl.len());
    }
    let bevel = |pre: &str, segs: usize| {
        let (s, _) = run(&format!("p = {pre} | bevel(\"convex\", 1.5, segs={segs}, corner_rule=\"inside\")"));
        let m = s.get_part("p").unwrap().as_ref().clone();
        solid(&m);
        m
    };
    for segs in 1..=3 {
        let l = bevel(&format!("load(\"{}\")", path("plate_l.obj")), segs);
        let r = bevel(&format!("load(\"{}\")", path("plate_r.obj")), segs);
        let e = mirror_error(&l, &r, 0);
        assert!(e < 1e-6, "segs {segs}: plate_l vs plate_r mirrored, {e}");
        for (name, part) in [("plate_l.obj", &l), ("plate_r.obj", &r)] {
            for axis in 0..2 {
                let m = bevel(&format!("load(\"{}\") | scale({})", path(name), ["-1,1,1", "1,-1,1"][axis]), segs);
                let e = mirror_error(part, &m, axis);
                assert!(e < 1e-6, "segs {segs}: {name} mirrored across {}, {e}", ["x", "y"][axis]);
            }
        }
    }
}

/// (case name, file, segments, Blender's own mirror asymmetry across x / y, Blender's points)
type BlenderCase = (String, String, usize, [f64; 2], Vec<marmor_core::math::Vec3>);

/// Largest distance from a point of either set to the nearest point of the other.
fn hausdorff(a: &[marmor_core::math::Vec3], b: &[marmor_core::math::Vec3]) -> f64 {
    let one = |x: &[marmor_core::math::Vec3], y: &[marmor_core::math::Vec3]| x.iter().map(|p| y.iter().map(|q| (*p - *q).len()).fold(f64::INFINITY, f64::fmin)).fold(0.0, f64::fmax);
    one(a, b).fmax(one(b, a))
}

#[test]
fn clamped_convex_bevel_equals_blender() {
    // The default corner rule and Blender's clamp (`bevel_limit_offset`): slotted blocks (slots 2
    // to 20 wide along x and y; one top split as before the symmetric boolean layout, slot_ex,
    // clamped to 2) bevelled 3 on their convex edges at 1 to 4 segments equal Blender 5.1's points
    // on the same .obj (fixtures/bevel_clamp), and a part's mirror image bevels to its mirror image
    // within Blender's own asymmetry there (its cube-corner rule is one-sided). (Not here: the slot
    // 20 wide along x at 3 and 4 segments, where two slid corners meet exactly at the clamped width
    // and Blender's result depends on the orientation, 0.043 / 0.094 between the two: Marmor's
    // equals Blender's on the mirrored file.)
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bevel_clamp");
    let text = std::fs::read_to_string(dir.join("blender.txt")).expect("fixture");
    let mut cases: Vec<BlenderCase> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("case ") {
            let p: Vec<&str> = rest.split('|').collect();
            cases.push((p[0].into(), p[1].into(), p[2].parse().expect("segs"), [p[3].parse().expect("asym"), p[4].parse().expect("asym")], Vec::new()));
        } else if let Some(rest) = line.strip_prefix("v ") {
            let c: Vec<f64> = rest.split_whitespace().map(|x| x.parse().expect("coord")).collect();
            cases.last_mut().expect("case").4.push(marmor_core::math::Vec3::new(c[0], c[1], c[2]));
        }
    }
    assert_eq!(cases.len(), 28);
    let flip = |v: &[marmor_core::math::Vec3], axis: usize| v.iter().map(|q| if axis == 0 { marmor_core::math::Vec3::new(-q.x, q.y, q.z) } else { marmor_core::math::Vec3::new(q.x, -q.y, q.z) }).collect::<Vec<_>>();
    for (name, file, segs, asym, bl) in &cases {
        let path = dir.join(file).to_string_lossy().replace('\\', "/");
        let src = format!("p = load(\"{path}\") | bevel(\"convex\", 3, segs={segs})");
        let (s, warn) = run(&src);
        let m = s.get_part("p").unwrap();
        solid(m);
        let d = hausdorff(&m.verts, bl);
        assert!(m.verts.len() == bl.len() && d < 1e-5, "{name}: V {} / {}, {d:.2e} off Blender", m.verts.len(), bl.len());
        for axis in 0..2 {
            if asym[axis] < 0.0 {
                continue;
            }
            let src_m = format!("p = load(\"{path}\") | scale({}) | bevel(\"convex\", 3, segs={segs})", ["-1,1,1", "1,-1,1"][axis]);
            let (sm, warn_m) = run(&src_m);
            assert_eq!(warn.iter().any(|w| w.contains("left sharp")), warn_m.iter().any(|w| w.contains("left sharp")), "{src_m}");
            let e = hausdorff(&m.verts, &flip(&sm.get_part("p").unwrap().verts, axis));
            assert!(e <= asym[axis] + 1e-5, "{name}: mirror error {e} across {} (Blender's {})", ["x", "y"][axis], asym[axis]);
        }
    }
}

#[test]
fn clamp_default_keeps_the_full_width_and_blender_clamps_as_blender() {
    // Parts of the test models as they enter their bevel (fixtures/bevel_clamp: the dispenser's
    // body and handle, the rifle's sight; boolean results whose coplanar faces are split by flat
    // edges). Blender's Clamp Overlap narrows the whole selection from each edge's neighbours in
    // its faces, flat ones included: the body to 1.09 of 4, the sight to 1 of 2, and the handle to
    // nothing (in-line vertices on its back face, where Blender's single-precision angle is past
    // pi). The default clamp keeps the full width where it fits (the sight: Blender's result with
    // Clamp Overlap off; the body and the handle at full width differ from Blender's elsewhere,
    // where flat edges of the boolean's split faces meet the band). `clamp="blender"`: Blender's
    // clamped result (the body: Blender's width; its octagon's bottom corners differ from
    // Blender's by 0.17 at any width, a corner-patch difference outside the clamp).
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bevel_clamp");
    let text = std::fs::read_to_string(dir.join("blender_parts.txt")).expect("fixture");
    let mut cases: Vec<(String, String, String, String, Vec<marmor_core::math::Vec3>)> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("case ") {
            let p: Vec<&str> = rest.split('|').collect();
            cases.push((p[0].into(), p[1].into(), p[2].into(), p[3].into(), Vec::new()));
        } else if let Some(rest) = line.strip_prefix("v ") {
            let c: Vec<f64> = rest.split_whitespace().map(|x| x.parse().expect("coord")).collect();
            cases.last_mut().expect("case").4.push(marmor_core::math::Vec3::new(c[0], c[1], c[2]));
        }
    }
    assert_eq!(cases.len(), 6);
    for (name, file, w, segs, bl) in &cases {
        let path = dir.join(file).to_string_lossy().replace('\\', "/");
        let clamp = if name.ends_with("_c") { ", clamp=\"blender\"" } else { "" };
        let src = format!("p = load(\"{path}\") | bevel(\"convex\", {w}, segs={segs}{clamp})");
        let (s, warn) = run(&src);
        let m = s.get_part("p").unwrap();
        solid(m);
        if clamp.is_empty() {
            assert!(!warn.iter().any(|w| w.contains("clamped")), "{src}: {warn:?}");
            if !name.starts_with("sight") {
                continue;
            }
        } else if name.starts_with("mid") {
            assert!(warn.iter().any(|w| w.contains("clamped to 1.0937")), "{src}: {warn:?}");
            continue;
        }
        let d = hausdorff(&m.verts, bl);
        assert!(m.verts.len() == bl.len() && d < 3e-4, "{name}: V {} / {}, {d:.2e} off Blender", m.verts.len(), bl.len());
    }
}
