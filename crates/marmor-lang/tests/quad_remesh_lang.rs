//! `remesh(mode="quad", ...)` (parity backlog G7).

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

#[test]
fn quad_remesh_of_a_bored_box_is_all_quads_and_keeps_the_shape() {
    let s = run("a = box(2, 2, 1) | cut(cyl(0.4, 2)) | remesh(mode=\"quad\", faces=1200, preserve_sharp=true)\nref = box(2, 2, 1) | cut(cyl(0.4, 2))");
    let a = s.get_part("a").unwrap();
    let r = s.get_part("ref").unwrap();
    let inv = MeshInvariants::compute(a);
    assert!(inv.is_valid_solid());
    assert_eq!(inv.genus, 1);
    assert!(a.faces.iter().all(|f| f.verts.len() == 4));
    let n = a.faces.len();
    assert!((800..=1800).contains(&n), "{n} faces");
    // The flat faces and the box edges are kept exactly; the bore is faceted more finely.
    let bb = a.aabb();
    assert!((bb.size().x - 2.0).abs() < 1e-9 && (bb.size().z - 1.0).abs() < 1e-9);
    assert!((a.signed_volume() / r.signed_volume() - 1.0).abs() < 0.01);
}

#[test]
fn face_count_and_options() {
    let s = run("a = sphere(1) | remesh(mode=\"quad\", faces=300)\n\
                 b = sphere(1) | remesh(mode=\"quad\", faces=2000)\n\
                 c = box(2, 1, 1) | remesh(mode=\"quad\", faces=500, preserve_sharp=false, symmetry=\"x\")\n\
                 d = box(2, 1, 1) | remesh(mode=\"quad\", faces=500, preserve_sharp=45)");
    let (a, b) = (s.get_part("a").unwrap().faces.len(), s.get_part("b").unwrap().faces.len());
    assert!(b > 4 * a, "{a} -> {b}");
    for k in ["a", "b", "c", "d"] {
        let m = s.get_part(k).unwrap();
        assert!(MeshInvariants::compute(m).is_valid_solid(), "{k}");
        assert!(m.faces.iter().all(|f| f.verts.len() == 4), "{k}");
    }
    // Box corners survive with preserve_sharp (default and 45 degrees).
    let d = s.get_part("d").unwrap();
    assert!((d.signed_volume() - 2.0).abs() < 1e-9);
}

#[test]
fn quad_remesh_usage_errors() {
    assert!(err("a = box(1, 1, 1) | remesh(faces=100)").contains("quad remesh option"));
    assert!(err("a = box(1, 1, 1) | remesh(mode=\"quad\", faces=3)").contains("faces="));
    assert!(err("a = box(1, 1, 1) | remesh(mode=\"quad\", voxel_size=0.1)").contains("voxel remesh option"));
    assert!(err("a = box(1, 1, 1) | remesh(mode=\"quad\", symmetry=\"w\")").contains("symmetry="));
    assert!(err("a = box(2, 1, 1, at=(0.5, 0, 0)) | remesh(mode=\"quad\", symmetry=\"x\")").contains("mirror-symmetric"));
    // Voxel modes are untouched.
    let s = run("a = box(1, 1, 1) | remesh(0.1)");
    assert!(MeshInvariants::compute(s.get_part("a").unwrap()).is_valid_solid());
}

/// Each face's edge ratio (longest over shortest edge) and smallest corner angle (degrees).
fn face_quality(m: &marmor_core::mesh::PolyMesh) -> (Vec<f64>, Vec<f64>) {
    let (mut ratio, mut angle) = (Vec::new(), Vec::new());
    for f in &m.faces {
        let p: Vec<_> = f.verts.iter().map(|&v| m.verts[v]).collect();
        let k = p.len();
        let edges: Vec<f64> = (0..k).map(|i| (p[(i + 1) % k] - p[i]).len()).collect();
        ratio.push(edges.iter().copied().fold(0.0, f64::fmax) / edges.iter().copied().fold(f64::INFINITY, f64::fmin).fmax(1e-12));
        let mut a = 180.0f64;
        for i in 0..k {
            let (u, w) = (p[(i + k - 1) % k] - p[i], p[(i + 1) % k] - p[i]);
            let c = u.dot(w) / (u.len() * w.len()).fmax(1e-12);
            a = a.fmin(c.clamp(-1.0, 1.0).facos().to_degrees());
        }
        angle.push(a);
    }
    ratio.sort_by(f64::total_cmp);
    angle.sort_by(f64::total_cmp);
    (ratio, angle)
}

/// Hard-surface parts at 2,000 faces with sharp edges kept, each input also scaled by 1 + k ulp
/// (k = 1..3): which faces come out worst depends on the lattice's phase, so one input says little.
///
/// The bounds are a regression guard, not a target: each is the worst seen in the 2026-12-17 study
/// (k = 0..8, handover/hard/quad_quality_study: all.sh, q2.py, table.txt). Tighten them when the
/// layout improves; loosen them only after a new study. Known defects they let through: the
/// plate's face count moves with the input's last bit (asked for 2,000, 1,660 to 2,210 over the
/// nine inputs); one or two faces at a bore rim can be thin (a leftover triangle split into three
/// quads: up to about 1:6, down to a few degrees); the gear's root fan (up to about 1:18). Blender
/// 5.1's QuadriFlow on the same inputs, max edge ratio / min corner angle: gear 13.0 / 0.0, plate
/// 7.5 / 0.2, bored box 3.7 / 23, bracket 2.5 / 47.
#[test]
fn hard_surface_face_quality() {
    let q = "remesh(mode=\"quad\", faces=2000, preserve_sharp=true, preserve_boundary=true)";
    struct Bound {
        name: &'static str,
        src: &'static str,
        /// Face count against the request: (min, max) ratio.
        faces: (f64, f64),
        irregular: usize,
        /// At most `.1` faces with an edge ratio above `.0`.
        ratio: (f64, usize),
        /// At most `.1` faces with a corner under `.0` degrees.
        angle: (f64, usize),
        p99: f64,
        /// No face above this ratio or under this angle.
        floor: (f64, f64),
    }
    let parts = [
        Bound { name: "gear", src: "gear(16, module=0.2, h=0.3, bore=0.3)", faces: (0.94, 1.06), irregular: 190, ratio: (15.0, 1), angle: (5.0, 1), p99: 3.25, floor: (18.4, 4.9) },
        Bound {
            name: "plate",
            src: "box(4,3,0.4) | cut(cyl(0.5,1)) | cut(cyl(0.15,1), at=[(1.2*cos(2*pi*i/6), 1.2*sin(2*pi*i/6), 0) for i in range(6)])",
            faces: (0.94, 1.11),
            irregular: 103,
            ratio: (8.0, 0),
            angle: (1.0, 0),
            p99: 3.25,
            floor: (8.0, 4.5),
        },
        Bound { name: "boxbore", src: "box(2,2,1) | cut(cyl(0.4,1.4))", faces: (0.94, 1.06), irregular: 48, ratio: (4.0, 2), angle: (15.0, 1), p99: 2.5, floor: (8.0, 1.0) },
        Bound {
            name: "bracket",
            src: "box(2,1,0.3) | add(box(0.3,1,1.5), at=(-0.85,0,0.6)) | fillet(0.2, edges=concave)",
            faces: (0.94, 1.06),
            irregular: 40,
            ratio: (5.0, 2),
            angle: (20.0, 3),
            p99: 1.55,
            floor: (6.5, 9.5),
        },
    ];
    for k in 0..4 {
        let f = 1.0 + k as f64 * f64::EPSILON;
        let src: String = parts.iter().map(|b| format!("{} = {} | scale({f:?}) | {q}\n", b.name, b.src)).collect();
        let s = run(&src);
        for b in &parts {
            let name = b.name;
            let m = s.get_part(name).unwrap();
            let inv = MeshInvariants::compute(m);
            assert!(inv.is_valid_solid(), "{name} k={k}");
            let n = m.faces.len() as f64 / 2000.0;
            assert!(n >= b.faces.0 && n <= b.faces.1, "{name} k={k}: {} faces", m.faces.len());
            let (ratio, angle) = face_quality(m);
            let over = ratio.iter().filter(|&&r| r > b.ratio.0).count();
            let under = angle.iter().filter(|&&a| a < b.angle.0).count();
            let p99 = ratio[(ratio.len() as f64 * 0.99) as usize];
            let (worst, sharpest) = (ratio[ratio.len() - 1], angle[0]);
            assert!(
                over <= b.ratio.1 && under <= b.angle.1 && p99 <= b.p99 && worst <= b.floor.0 && sharpest >= b.floor.1,
                "{name} k={k}: {over} faces above edge ratio {}, {under} under {} degrees, 99th percentile ratio {p99:.2}, worst {worst:.2} / {sharpest:.1} degrees",
                b.ratio.0,
                b.angle.0
            );
            let adj = m.build_adjacency();
            let mut val = std::collections::HashMap::new();
            for e in adj.edge_faces.keys() {
                *val.entry(e.0).or_insert(0usize) += 1;
                *val.entry(e.1).or_insert(0usize) += 1;
            }
            let irr = val.values().filter(|&&v| v != 4).count();
            assert!(irr <= b.irregular, "{name} k={k}: {irr} irregular vertices");
        }
    }
}

/// (irregular vertices, layout) of each quad remesh note, in order.
fn note_layouts(s: &Scene) -> Vec<(usize, String)> {
    s.query_notes
        .iter()
        .filter(|n| n.starts_with("remesh quad: ") && n.contains(" irregular vertices"))
        .map(|n| {
            let irr = n.split(" irregular vertices").next().and_then(|h| h.rsplit(' ').next()).and_then(|k| k.parse().ok()).unwrap_or(usize::MAX);
            let layout = n.split("layout: ").nth(1).unwrap_or_default().to_string();
            (irr, layout)
        })
        .collect()
}

/// The default path on smooth parts (Blender's defaults: no sharp edges kept): the cross field
/// lays out the surface at every count from 1,000 to 8,000 faces, never the triangle pairing, and
/// the irregular vertices stay under 5 sqrt(faces) (Blender 5.1's QuadriFlow: 8 on sphere(1) at
/// 4,000; the pairing gave 359 there and about 1,000 on an icosphere at 8,000).
#[test]
fn smooth_parts_use_the_cross_field_from_1000_to_8000_faces() {
    let shapes = ["sphere(1)", "icosphere(1)", "torus(1, 0.3)", "cyl(0.5, 1)"];
    let counts = [1000usize, 2000, 4000, 8000];
    let mut src = String::new();
    for (i, sh) in shapes.iter().enumerate() {
        for (j, n) in counts.iter().enumerate() {
            src.push_str(&format!("p{i}_{j} = {sh} | remesh(mode=\"quad\", faces={n})\n"));
        }
    }
    let s = run(&src);
    let notes = note_layouts(&s);
    assert_eq!(notes.len(), shapes.len() * counts.len(), "{:?}", s.query_notes);
    for (k, (irr, layout)) in notes.iter().enumerate() {
        let (sh, n) = (shapes[k / counts.len()], counts[k % counts.len()]);
        assert!(layout.starts_with("cross field"), "{sh} at {n}: layout {layout}");
        let ceiling = (5.0 * (n as f64).sqrt()) as usize;
        assert!(*irr <= ceiling, "{sh} at {n}: {irr} irregular vertices (ceiling {ceiling})");
        let m = s.get_part(&format!("p{}_{}", k / counts.len(), k % counts.len())).unwrap();
        assert!(MeshInvariants::compute(m).is_valid_solid(), "{sh} at {n}");
        assert!(m.faces.iter().all(|f| f.verts.len() == 4), "{sh} at {n}");
    }
}

/// A last-bit change of the input (another platform's sin and cos round differently) keeps the
/// field layout: sphere(1) at 4,000 faces and the 20-tooth gear at the defaults, scaled by
/// 1 + k ulp for k = 0..7. Before the local patches for a relaxation fold and for a stray, 4 of
/// 40 such spheres and 14 of 40 such gears fell back to the triangle pairing (k = 3 and k = 1
/// here, with the libm maths).
#[test]
fn a_last_bit_change_keeps_the_field_layout() {
    let mut src = String::new();
    for k in 0..8 {
        let f = 1.0 + k as f64 * f64::EPSILON;
        src.push_str(&format!("s{k} = sphere(1) | scale({f:?}) | remesh(mode=\"quad\", faces=4000)\n"));
        src.push_str(&format!("g{k} = gear(20, module=0.2, h=0.6, bore=0.5) | scale({f:?}) | remesh(mode=\"quad\")\n"));
    }
    let s = run(&src);
    let notes = note_layouts(&s);
    assert_eq!(notes.len(), 16, "{:?}", s.query_notes);
    for (i, (_, layout)) in notes.iter().enumerate() {
        let name = format!("{}{}", if i % 2 == 0 { "s" } else { "g" }, i / 2);
        assert!(layout.starts_with("cross field"), "{name}: layout {layout}");
        assert!(MeshInvariants::compute(s.get_part(&name).unwrap()).is_valid_solid(), "{name}");
    }
}

/// Gears at the defaults (preserve_sharp off): their hard edges are kept as layout lines (a smooth
/// field folds over a 90-degree edge), the layout is the field and structured grids, not the
/// triangle pairing, and the note names preserve_sharp=true. Blender 5.1's QuadriFlow on the same
/// gears: 166, 204 and 138 irregular vertices, the teeth rounded by about 0.1.
#[test]
fn gears_at_the_defaults_keep_their_edges_and_use_the_field() {
    let s = run("g16 = gear(16, module=0.2, h=0.3, bore=0.3) | remesh(mode=\"quad\", faces=2000)\n\
                 g20 = gear(20, module=0.2, h=0.6, bore=0.5) | remesh(mode=\"quad\")\n\
                 g12 = gear(12, module=0.5, h=1, bore=1) | remesh(mode=\"quad\")\n\
                 r16 = gear(16, module=0.2, h=0.3, bore=0.3)");
    let notes = note_layouts(&s);
    assert_eq!(notes.len(), 3, "{:?}", s.query_notes);
    for ((irr, layout), (name, irr_max)) in notes.iter().zip([("g16", 220), ("g20", 280), ("g12", 240)]) {
        assert!(layout.starts_with("cross field"), "{name}: layout {layout}");
        assert!(*irr <= irr_max, "{name}: {irr} irregular vertices");
        let m = s.get_part(name).unwrap();
        assert!(MeshInvariants::compute(m).is_valid_solid(), "{name}");
    }
    assert_eq!(s.query_notes.iter().filter(|n| n.contains("kept") && n.contains("preserve_sharp=true")).count(), 3, "{:?}", s.query_notes);
    // The teeth keep their shape: the volume is the input's.
    let (g, r) = (s.get_part("g16").unwrap(), s.get_part("r16").unwrap());
    assert!((g.signed_volume() / r.signed_volume() - 1.0).abs() < 0.01);
}
