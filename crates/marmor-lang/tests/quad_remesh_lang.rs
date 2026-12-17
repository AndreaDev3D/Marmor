//! `remesh(mode="quad", ...)` (parity backlog G7).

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

/// Largest edge ratio and smallest corner angle (degrees) over the faces of `m`.
fn face_quality(m: &marmor_core::mesh::PolyMesh) -> (f64, f64) {
    let (mut aspect, mut angle) = (0.0f64, 180.0f64);
    for f in &m.faces {
        let p: Vec<_> = f.verts.iter().map(|&v| m.verts[v]).collect();
        let k = p.len();
        let edges: Vec<f64> = (0..k).map(|i| (p[(i + 1) % k] - p[i]).len()).collect();
        aspect = aspect.max(edges.iter().copied().fold(0.0, f64::max) / edges.iter().copied().fold(f64::INFINITY, f64::min).max(1e-12));
        for i in 0..k {
            let (a, b) = (p[(i + k - 1) % k] - p[i], p[(i + 1) % k] - p[i]);
            let c = a.dot(b) / (a.len() * b.len()).max(1e-12);
            angle = angle.min(c.clamp(-1.0, 1.0).acos().to_degrees());
        }
    }
    (aspect, angle)
}

/// Hard-surface parts at 2,000 faces with sharp edges kept: the count is within 6% of the request,
/// and the faces stay within today's quality (Blender 5.1's QuadriFlow on the same inputs: gear
/// 13.0 / 0.0 degrees, plate 7.5 / 0.2, bored box 3.7 / 23, bracket 2.5 / 47; max edge ratio /
/// min corner angle). Guards against regressions; the gear's root fan, the plate's bolt-hole
/// sliver and the bracket's fillet ends are the known weak spots.
#[test]
fn hard_surface_face_quality() {
    let q = "remesh(mode=\"quad\", faces=2000, preserve_sharp=true, preserve_boundary=true)";
    let s = run(&format!(
        "gear = gear(16, module=0.2, h=0.3, bore=0.3) | {q}\n\
         plate = box(4,3,0.4) | cut(cyl(0.5,1)) | cut(cyl(0.15,1), at=[(1.2*cos(2*pi*i/6), 1.2*sin(2*pi*i/6), 0) for i in range(6)]) | {q}\n\
         boxbore = box(2,2,1) | cut(cyl(0.4,1.4)) | {q}\n\
         bracket = box(2,1,0.3) | add(box(0.3,1,1.5), at=(-0.85,0,0.6)) | fillet(0.2, edges=concave) | {q}"
    ));
    // (name, max edge ratio, min corner angle, max irregular vertices)
    for (name, aspect_max, angle_min, irr_max) in [("gear", 15.0, 5.0, 190), ("plate", 8.0, 1.0, 100), ("boxbore", 4.0, 15.0, 48), ("bracket", 5.0, 20.0, 40)] {
        let m = s.get_part(name).unwrap();
        let inv = MeshInvariants::compute(m);
        assert!(inv.is_valid_solid(), "{name}");
        let n = m.faces.len() as f64;
        assert!((n / 2000.0 - 1.0).abs() <= 0.06, "{name}: {n} faces");
        let (aspect, angle) = face_quality(m);
        assert!(aspect <= aspect_max && angle >= angle_min, "{name}: max edge ratio {aspect:.2}, min angle {angle:.1}");
        let adj = m.build_adjacency();
        let mut val = std::collections::HashMap::new();
        for e in adj.edge_faces.keys() {
            *val.entry(e.0).or_insert(0usize) += 1;
            *val.entry(e.1).or_insert(0usize) += 1;
        }
        let irr = val.values().filter(|&&k| k != 4).count();
        assert!(irr <= irr_max, "{name}: {irr} irregular vertices");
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
