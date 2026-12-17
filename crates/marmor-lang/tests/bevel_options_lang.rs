//! The Bevel modifier's remaining options, against Blender 5.1:
//!
//! - defaults: `bevel()` is Blender's modifier as added (every edge sharper than 30 degrees,
//!   width 0.1, one segment), `bevel(0.2)` a width; `fillet()` rounds at 0.1 and `shell()` is
//!   0.01 thick (Solidify's default); `inset()` / `extrude()` keep their amount required (Blender's
//!   operators start at 0, which changes nothing) and say so;
//! - `material=` (the new faces' slot), `face_strength=` (Weak corner patches, Medium bands,
//!   Strong rebuilt or all other faces) and `mark_seam=` (a seam on a bevelled edge moves to its
//!   band's two borders), cube cases face for face from Blender's Bevel modifier;
//! - `mode="absolute"` and `mode="percent"`: each new edge runs through the points that far (or
//!   that share of their length) along the face's edges beside the bevelled one, so a chain
//!   ending on a slanted face tapers as in Blender (vertex for vertex).

use marmor_core::fmath::Fmath;
use marmor_core::marks::{edge_marks, face_strengths, EdgeMark};
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};
use std::collections::BTreeMap;

fn run(src: &str) -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n-> {e}"));
    assert!(obs.ok, "{src}");
    s
}

fn fails(src: &str) -> String {
    let mut s = Scene::new();
    match eval_script(&mut s, Dialect::Pipe, src) {
        Err(e) => e,
        Ok(obs) => {
            assert!(!obs.ok, "{src} should fail");
            format!("{obs:?}")
        }
    }
}

fn part(s: &Scene, name: &str) -> PolyMesh {
    s.get_part(name).map(|m| PolyMesh::clone(m)).unwrap_or_else(|e| panic!("no part {name}: {e:?}"))
}

/// Largest distance from a point of either set to the nearest point of the other.
fn hausdorff(a: &[Vec3], b: &[Vec3]) -> f64 {
    let one = |x: &[Vec3], y: &[Vec3]| x.iter().map(|p| y.iter().map(|q| (*p - *q).len()).fold(f64::INFINITY, f64::fmin)).fold(0.0, f64::fmax);
    one(a, b).fmax(one(b, a))
}

#[test]
fn no_argument_forms_take_blenders_defaults() {
    let s = run(concat!(
        "a = box(2,2,2) | bevel()\n",
        "b = box(2,2,2) | bevel(\"all\", 0.1, segs=1, angle=30)\n",
        "c = box(2,2,2) | bevel(0.2)\n",
        "d = box(2,2,2) | bevel(\"all\", 0.2)\n",
        "e = box(2,2,2) | bevel(0.2, 2)\n",
        "f = box(2,2,2) | bevel(\"all\", 0.2, 2)\n",
        "g = box(2,2,2) | fillet()\n",
        "h = box(2,2,2) | fillet(0.1)\n",
        "i = box(2,2,2) | shell()\n",
        "j = box(2,2,2) | shell(0.01)\n",
    ));
    for (x, y) in [("a", "b"), ("c", "d"), ("e", "f"), ("g", "h"), ("i", "j")] {
        let (p, q) = (part(&s, x), part(&s, y));
        assert_eq!(p.verts, q.verts, "{x} vs {y}");
        assert_eq!(p.faces.len(), q.faces.len(), "{x} vs {y}");
    }
    // Blender's Bevel modifier on the default cube: 24 vertices, 26 faces, corners 0.1 in.
    let a = part(&s, "a");
    assert_eq!((a.verts.len(), a.faces.len()), (24, 26));
    assert!(a.verts.iter().all(|p| (p.x.abs() - 0.9).abs() < 1e-9 || (p.x.abs() - 1.0).abs() < 1e-9));
    // Inset and extrude still need their amount (Blender's start at 0), and say so.
    for (src, what) in [("a = box(2,2,2) | inset(\"top\")", "Inset Faces starts at 0"), ("a = box(2,2,2) | extrude(\"top\")", "Extrude starts at 0")] {
        let e = fails(src);
        assert!(e.contains(what), "{src}: {e}");
    }
    let e = fails("a = box(2,2,2) | inset()");
    assert!(e.contains("missing faces selector, e.g. inset(\"top\", 0.1)"), "{e}");
    let e = fails("a = box(2,2,2) | bevel(0.1, w=0.2)");
    assert!(e.contains("a number first is the width"), "{e}");
}

/// (material slot, face strength 1 weak / 2 medium / 3 strong, corner count) -> faces, as
/// Blender 5.1's Bevel modifier gives them (width 0.2; material index 1; one face of material 2).
type Census = BTreeMap<(u16, u8, usize), usize>;

fn census(m: &PolyMesh) -> Census {
    let fs = face_strengths(m);
    let mut out = Census::new();
    for (f, s) in m.faces.iter().zip(fs) {
        *out.entry((f.mat_id, s, f.verts.len())).or_insert(0) += 1;
    }
    out
}

/// (name, edges, segs, face_strength, census of (material, strength kind, sides) -> count).
type CensusCase<'a> = (&'a str, &'a str, usize, &'a str, &'a [((u16, u8, usize), usize)]);
/// (slab angle, edges, mode, width, segs, Blender's vertices).
type SlantCase<'a> = (i32, &'a str, &'a str, f64, usize, &'a [(f64, f64, f64)]);

#[test]
fn material_and_face_strength_match_blender_face_for_face() {
    let one = "z>0.9 and y>0.9";
    let three = "(z>0.9 and y>0.9) or (z>0.9 and x>0.9) or (x>0.9 and y>0.9)";
    // Blender 5.1 (bevel_weight limit on the edges, width 0.2, material=1, Face Strength mode).
    let blender: &[CensusCase] = &[
        ("one_new", one, 2, "new", &[((0, 2, 4), 4), ((0, 2, 6), 1), ((1, 2, 4), 2), ((2, 2, 6), 1)]),
        ("one_affected", one, 2, "affected", &[((0, 2, 4), 2), ((0, 3, 4), 2), ((0, 3, 6), 1), ((1, 2, 4), 2), ((2, 3, 6), 1)]),
        ("one_all", one, 2, "all", &[((0, 3, 4), 4), ((0, 3, 6), 1), ((1, 2, 4), 2), ((2, 3, 6), 1)]),
        ("all2_none", "all", 2, "none", &[((0, 2, 4), 5), ((1, 2, 4), 48), ((2, 2, 4), 1)]),
        ("all2_new", "all", 2, "new", &[((0, 2, 4), 5), ((1, 1, 4), 24), ((1, 2, 4), 24), ((2, 2, 4), 1)]),
        ("all2_affected", "all", 2, "affected", &[((0, 3, 4), 5), ((1, 1, 4), 24), ((1, 2, 4), 24), ((2, 3, 4), 1)]),
        ("all1_new", "all", 1, "new", &[((0, 2, 4), 5), ((1, 1, 3), 8), ((1, 2, 4), 12), ((2, 2, 4), 1)]),
        ("all1_all", "all", 1, "all", &[((0, 3, 4), 5), ((1, 1, 3), 8), ((1, 2, 4), 12), ((2, 3, 4), 1)]),
        ("three_new", three, 2, "new", &[((0, 2, 4), 3), ((0, 2, 6), 2), ((1, 1, 4), 3), ((1, 2, 4), 6), ((2, 2, 6), 1)]),
        ("three_affected", three, 2, "affected", &[((0, 3, 4), 3), ((0, 3, 6), 2), ((1, 1, 4), 3), ((1, 2, 4), 6), ((2, 3, 6), 1)]),
    ];
    let mut src = String::from("c = box(2,2,2) | mat(\"m0\") | mat(\"m1\", faces=\"z>5\") | mat(\"m2\", faces=\"left\")\n");
    for (name, sel, segs, mode, _) in blender {
        // (By slot index and by name alike.)
        let m = if name.starts_with("one") { "\"m1\"" } else { "1" };
        src += &format!("{name} = c | bevel(\"{sel}\", 0.2, segs={segs}, material={m}, face_strength=\"{mode}\", harden_normals=false)\n");
    }
    let s = run(&src);
    for (name, _, _, _, want) in blender {
        let want: Census = want.iter().copied().collect();
        assert_eq!(census(&part(&s, name)), want, "{name}");
    }
    // Without material= the new faces keep the material of the faces beside them.
    let s = run("c = box(2,2,2) | mat(\"m0\") | mat(\"m2\", faces=\"left\")\nb = c | bevel(\"all\", 0.2, segs=2)");
    assert!(part(&s, "b").faces.iter().filter(|f| f.has_tag("bevel")).all(|f| f.mat_id <= 1));
    // A slot the part does not have, or a name it does not use, is refused.
    let e = fails("c = box(2,2,2) | mat(\"m0\")\nb = c | bevel(\"all\", 0.2, material=3)");
    assert!(e.contains("slot index 0..0"), "{e}");
    let e = fails("c = box(2,2,2) | mat(\"m0\")\nb = c | bevel(\"all\", 0.2, material=\"brass\")");
    assert!(e.contains("not one of the part's materials (\"m0\")"), "{e}");
    let e = fails("c = box(2,2,2)\nb = c | bevel(\"all\", 0.2, face_strength=\"strong\")");
    assert!(e.contains("unknown face_strength"), "{e}");
}

#[test]
fn face_strength_keeps_the_strengths_faces_had() {
    // A second bevel with face_strength="new" leaves the first one's weak patches weak.
    let s = run(concat!(
        "a = box(2,2,2) | bevel(\"(z>0.9 and y>0.9) or (z>0.9 and x>0.9) or (x>0.9 and y>0.9)\", 0.2, segs=2, face_strength=\"new\", harden_normals=false)\n",
        "b = a | bevel(\"(z<-0.9 and y<-0.9) or (z<-0.9 and x<-0.9) or (x<-0.9 and y<-0.9)\", 0.2, segs=2, face_strength=\"new\", harden_normals=false)\n",
    ));
    let (a, b) = (part(&s, "a"), part(&s, "b"));
    let weak = |m: &PolyMesh| face_strengths(m).iter().filter(|&&x| x == 1).count();
    assert_eq!(weak(&a), 3, "a: one corner patch of 3 faces");
    assert_eq!(weak(&b), 6, "b: both bevels' patches");
}

#[test]
fn mark_seam_moves_a_seam_to_the_band_borders_as_blender() {
    let s = run(concat!(
        "c = box(2,2,2) | seam(\"z>0.9 and y>0.9\")\n",
        "one = c | bevel(\"z>0.9 and y>0.9\", 0.2, segs=2, mark_seam=true)\n",
        "all2 = c | bevel(\"all\", 0.2, segs=2, mark_seam=true)\n",
        "all1 = c | bevel(\"all\", 0.2, segs=1, mark_seam=true)\n",
        "three = c | bevel(\"(z>0.9 and y>0.9) or (z>0.9 and x>0.9) or (x>0.9 and y>0.9)\", 0.2, segs=2, mark_seam=true)\n",
        "plain = c | bevel(\"all\", 0.2, segs=2)\n",
    ));
    // Blender 5.1: the two borders of the seam edge's band, nothing else.
    let v = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
    let cases = [
        ("one", [(v(-1.0, 0.8, 1.0), v(1.0, 0.8, 1.0)), (v(1.0, 1.0, 0.8), v(-1.0, 1.0, 0.8))]),
        ("all2", [(v(-0.8, 0.8, 1.0), v(0.8, 0.8, 1.0)), (v(0.8, 1.0, 0.8), v(-0.8, 1.0, 0.8))]),
        ("all1", [(v(-0.8, 0.8, 1.0), v(0.8, 0.8, 1.0)), (v(0.8, 1.0, 0.8), v(-0.8, 1.0, 0.8))]),
        ("three", [(v(-1.0, 0.8, 1.0), v(0.8, 0.8, 1.0)), (v(0.8, 1.0, 0.8), v(-1.0, 1.0, 0.8))]),
    ];
    for (name, want) in cases {
        let m = part(&s, name);
        let got = edge_marks(&m, EdgeMark::Seam);
        assert_eq!(got.len(), 2, "{name}: {got:?}");
        for (p, q) in want {
            let hit = got.iter().any(|&(a, b)| {
                let (x, y) = (m.verts[a], m.verts[b]);
                ((x - p).len() < 1e-9 && (y - q).len() < 1e-9) || ((x - q).len() < 1e-9 && (y - p).len() < 1e-9)
            });
            assert!(hit, "{name}: no seam {p:?}-{q:?} in {got:?}");
        }
    }
    // Without mark_seam the seam goes with the edge.
    assert!(edge_marks(&part(&s, "plain"), EdgeMark::Seam).is_empty());
}

#[test]
fn absolute_and_percent_widths_match_blender_on_a_slanted_end() {
    // Box 4 x 1 x 0.3 cut by a slab turned `a` degrees: the top edge along y = +-0.5 ends on the
    // slanted face; Blender 5.1's Bevel modifier, vertex for vertex.
    let cases: &[SlantCase] = &[
        (20, "y>0.49", "absolute", 0.05, 2, &[(-1.253837, -0.500000, -0.150000), (-1.253837, -0.500000, 0.150000), (-1.617807, 0.500000, -0.150000), (2.000000, -0.500000, -0.150000), (2.000000, -0.500000, 0.150000), (2.000000, 0.500000, -0.150000), (-1.600706, 0.453015, 0.150000), (-1.617807, 0.500000, 0.100000), (-1.612799, 0.486239, 0.135355), (2.000000, 0.500000, 0.100000), (2.000000, 0.450000, 0.150000), (2.000000, 0.485355, 0.135355)]),
        (-35, "y<-0.49", "absolute", 0.05, 3, &[(-1.629329, -0.500000, -0.150000), (-0.929122, 0.500000, -0.150000), (-0.929122, 0.500000, 0.150000), (2.000000, -0.500000, -0.150000), (2.000000, 0.500000, -0.150000), (2.000000, 0.500000, 0.150000), (-1.629329, -0.500000, 0.100000), (-1.600650, -0.459042, 0.150000), (-1.625487, -0.494513, 0.125000), (-1.614990, -0.479521, 0.143301), (2.000000, -0.450000, 0.150000), (2.000000, -0.500000, 0.100000), (2.000000, -0.475000, 0.143301), (2.000000, -0.493301, 0.125000)]),
        (45, "y>0.49", "percent", 5.0, 2, &[(-0.585786, -0.500000, -0.150000), (-0.585786, -0.500000, 0.150000), (-1.585786, 0.500000, -0.150000), (2.000000, -0.500000, -0.150000), (2.000000, -0.500000, 0.150000), (2.000000, 0.500000, -0.150000), (-1.535787, 0.450000, 0.150000), (-1.585786, 0.500000, 0.135000), (-1.571142, 0.485355, 0.145607), (2.000000, 0.500000, 0.135000), (2.000000, 0.450000, 0.150000), (2.000000, 0.485355, 0.145607)]),
        (-35, "y<-0.49", "percent", 5.0, 1, &[(-1.629329, -0.500000, -0.150000), (-0.929122, 0.500000, -0.150000), (-0.929122, 0.500000, 0.150000), (2.000000, -0.500000, -0.150000), (2.000000, 0.500000, -0.150000), (2.000000, 0.500000, 0.150000), (-1.629329, -0.500000, 0.135000), (-1.594319, -0.450000, 0.150000), (2.000000, -0.450000, 0.150000), (2.000000, -0.500000, 0.135000)]),
    ];
    for &(a, side, mode, w, segs, bl) in cases {
        let src = format!("b = box(4, 1, 0.3) | cut(box(2, 12, 4) | rot(0, 0, {a}) | move(-2.5, 0, 0))\nr = b | bevel(\"boundary(top) and {side}\", {w}, segs={segs}, mode=\"{mode}\")");
        let r = part(&run(&src), "r");
        let bl: Vec<Vec3> = bl.iter().map(|&(x, y, z)| Vec3::new(x, y, z)).collect();
        let d = hausdorff(&r.verts, &bl);
        assert!(r.verts.len() == bl.len() && d < 1e-5, "{mode} a={a} {side} segs={segs}: {} vs {} vertices, {d:.2e} off", r.verts.len(), bl.len());
    }
    // On a box (edges beside every bevelled edge square to it) absolute is the offset width.
    let s = run("a = box(4, 1, 0.3) | bevel(\"all\", 0.05, segs=2, mode=\"absolute\")\nb = box(4, 1, 0.3) | bevel(\"all\", 0.05, segs=2)");
    assert!(hausdorff(&part(&s, "a").verts, &part(&s, "b").verts) < 1e-12);
}
