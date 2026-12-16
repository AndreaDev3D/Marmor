//! Separate: loose shells and materials into separate meshes.

use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh::{Material, PolyMesh};
use marmor_core::primitives::{make_box, make_sphere};
use marmor_core::separate::{shell_ids, split_by_material, split_shells};

fn moved(mut m: PolyMesh, d: Vec3) -> PolyMesh {
    for p in &mut m.verts {
        *p += d;
    }
    m
}

/// Concatenate meshes as shells of one mesh (no welding).
fn join(parts: &[PolyMesh]) -> PolyMesh {
    let mut out = parts[0].clone();
    for p in &parts[1..] {
        let base = out.verts.len();
        out.verts.extend_from_slice(&p.verts);
        for f in &p.faces {
            let mut g = f.clone();
            g.verts.iter_mut().for_each(|v| *v += base);
            out.faces.push(g);
        }
    }
    out
}

fn assert_closed(name: &str, m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.watertight && inv.consistent_winding && inv.non_manifold_edges == 0 && inv.components == 1, "{name}: {inv:?}");
}

#[test]
fn loose_parts_largest_first() {
    let small = moved(make_box(1.0, 1.0, 1.0, 1), Vec3::new(5.0, 0.0, 0.0));
    let big = make_box(2.0, 2.0, 2.0, 1);
    let ball = moved(make_sphere(0.8, 16, 8, 1), Vec3::new(-5.0, 0.0, 0.0));
    let m = join(&[small, big, ball]);
    let (_, n) = shell_ids(&m);
    assert_eq!(n, 3);
    let pieces = split_shells(&m);
    assert_eq!(pieces.len(), 3);
    let vols: Vec<f64> = pieces.iter().map(|p| p.signed_volume()).collect();
    assert!((vols[0] - 8.0).abs() < 1e-9 && (vols[2] - 1.0).abs() < 1e-9, "{vols:?}");
    for (i, p) in pieces.iter().enumerate() {
        assert_closed(&format!("piece {i}"), p);
    }
    let total: usize = pieces.iter().map(|p| p.faces.len()).sum();
    assert_eq!(total, m.faces.len());
    // One shell: one piece, unchanged.
    let one = split_shells(&make_box(1.0, 1.0, 1.0, 1));
    assert_eq!(one.len(), 1);
}

#[test]
fn by_material() {
    let mut a = make_box(1.0, 1.0, 1.0, 1);
    let mut b = moved(make_box(1.0, 1.0, 1.0, 1), Vec3::new(3.0, 0.0, 0.0));
    let c = moved(make_box(1.0, 1.0, 1.0, 1), Vec3::new(6.0, 0.0, 0.0));
    let steel = Material { name: "steel".into(), ..Default::default() };
    let glass = Material { name: "glass".into(), ..Default::default() };
    a.materials = vec![Material::default(), steel.clone(), glass.clone()];
    a.faces.iter_mut().for_each(|f| f.mat_id = 1);
    b.faces.iter_mut().for_each(|f| f.mat_id = 2);
    let mut m = join(&[a, b, c]);
    m.materials = vec![Material::default(), steel, glass];
    let pieces = split_by_material(&m).expect("by material");
    let names: Vec<&str> = pieces.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["default", "steel", "glass"]);
    for (name, p) in &pieces {
        assert_closed(name, p);
        assert!(p.faces.iter().all(|f| p.materials[f.mat_id as usize].name == *name), "{name}: material ids not remapped");
    }
    // A shell with two materials cannot be separated without opening it.
    m.faces[0].mat_id = 2;
    assert!(split_by_material(&m).unwrap_err().contains("mixes materials"));
}
