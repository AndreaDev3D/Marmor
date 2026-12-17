//! Laplacian and corrective smoothing (D5) and the sculpt mesh filters (S1).

use marmor_core::fmath::Fmath;
use marmor_core::deformers::{self as df, Filter, Influence, LaplacianSmoothOpts};
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh_tools::{smooth_verts, subdivide};
use marmor_core::selection::VertSelector;
use marmor_core::PolyMesh;

const BUDGET: usize = 1_000_000;

fn cube(levels: usize) -> PolyMesh {
    subdivide(&marmor_core::primitives::make_box(2.0, 2.0, 2.0, 1), levels, BUDGET, 1).expect("test fixture is valid")
}

fn assert_solid(m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.watertight && inv.non_manifold_edges == 0 && inv.boundary_edges == 0 && inv.consistent_winding, "{inv:?}");
    assert!(m.signed_volume() > 0.0);
}

fn sel(s: &str) -> Influence {
    Influence { sel: Some(VertSelector::parse_simple(s).expect("test fixture is valid")), ..Default::default() }
}

#[test]
fn laplacian_smooth_keeps_the_volume() {
    let c = cube(3);
    let keep = df::laplacian_smooth(&c, &LaplacianSmoothOpts { lambda: 1.0, iterations: 5, ..Default::default() }).unwrap();
    assert_solid(&keep);
    // Blender keeps the volume of the faces fanned from their first corner; measured with the
    // shorter diagonal of each (now bent) quad that is 8.004, Blender's own result 8.004417.
    assert!((keep.signed_volume() - 8.004417).abs() < 1e-3, "volume kept: {}", keep.signed_volume());
    // Rounder: the corners come in.
    let corner = keep.verts.iter().map(|p| p.len()).fold(0.0, f64::fmax);
    assert!(corner < 3f64.sqrt() - 0.05, "{corner}");
    let shrink = df::laplacian_smooth(&c, &LaplacianSmoothOpts { lambda: 1.0, iterations: 5, preserve_volume: false, ..Default::default() }).unwrap();
    assert_solid(&shrink);
    assert!(shrink.signed_volume() < 7.9, "{}", shrink.signed_volume());
    // Implicit steps stay stable with a huge lambda.
    let big = df::laplacian_smooth(&c, &LaplacianSmoothOpts { lambda: 50.0, iterations: 3, ..Default::default() }).unwrap();
    assert_solid(&big);
    // lambda 0 or no iterations change nothing.
    let none = df::laplacian_smooth(&c, &LaplacianSmoothOpts { lambda: 0.0, ..Default::default() }).unwrap();
    assert_eq!(none.verts, c.verts);
    assert!(df::laplacian_smooth(&c, &LaplacianSmoothOpts { lambda: -1.0, ..Default::default() }).is_err());
    assert!(df::laplacian_smooth(&c, &LaplacianSmoothOpts { iterations: 201, ..Default::default() }).is_err());
}

#[test]
fn laplacian_smooth_on_a_selection() {
    let c = cube(3);
    let out = df::laplacian_smooth(&c, &LaplacianSmoothOpts { lambda: 1.0, iterations: 3, preserve_volume: false, influence: sel("z>0.5"), ..Default::default() }).unwrap();
    assert_solid(&out);
    for (p, q) in c.verts.iter().zip(&out.verts) {
        if p.z <= 0.5 {
            assert_eq!(p, q);
        }
    }
    assert!(out.verts.iter().zip(&c.verts).any(|(q, p)| (*q - *p).len() > 1e-3));
}

#[test]
fn corrective_smooth_restores_the_rest_detail() {
    let rest = cube(3);
    // A rest shape unchanged: corrective smoothing gives it back (its detail is its own).
    let same = df::corrective_smooth(&rest, &rest, 0.5, 5, 1.0, &Influence::all()).unwrap();
    for (p, q) in rest.verts.iter().zip(&same.verts) {
        assert!((*p - *q).len() < 1e-9, "{p:?} -> {q:?}");
    }
    // Translated deformation: also exact.
    let mut moved = rest.clone();
    for p in &mut moved.verts {
        *p += Vec3::new(0.3, 0.0, 0.0);
    }
    let back = df::corrective_smooth(&moved, &rest, 0.5, 5, 1.0, &Influence::all()).unwrap();
    for (p, q) in moved.verts.iter().zip(&back.verts) {
        assert!((*p - *q).len() < 1e-9);
    }
    // A noisy deformation is smoothed towards the rest's shape.
    let mut noisy = rest.clone();
    for (i, p) in noisy.verts.iter_mut().enumerate() {
        *p += Vec3::new(0.0, 0.0, 0.04 * (marmor_core::noise::random(i as f64) - 0.5));
    }
    let fixed = df::corrective_smooth(&noisy, &rest, 0.5, 10, 1.0, &Influence::all()).unwrap();
    assert_solid(&fixed);
    let err = |m: &PolyMesh| m.verts.iter().zip(&rest.verts).map(|(a, b)| (*a - *b).len()).sum::<f64>();
    assert!(err(&fixed) < err(&noisy) * 0.8, "{} vs {}", err(&fixed), err(&noisy));
    let other = cube(2);
    assert!(df::corrective_smooth(&rest, &other, 0.5, 5, 1.0, &Influence::all()).unwrap_err().contains("same vertices"));
    // Faces split by a deformer are fine: only the vertices must match.
    let tri = marmor_core::mesh_tools::triangulate(&rest, 4).unwrap();
    let ok = df::corrective_smooth(&tri, &rest, 0.5, 5, 1.0, &Influence::all()).unwrap();
    assert_eq!(ok.verts.len(), rest.verts.len());
}

#[test]
fn filters() {
    let c = cube(2);
    let fat = df::mesh_filter(&c, Filter::Inflate(0.1), &Influence::all()).unwrap();
    assert_solid(&fat);
    assert!(fat.signed_volume() > 8.5);
    // Face centres move straight out by 0.1.
    let top_centre = fat.verts.iter().zip(&c.verts).find(|(_, p)| (**p - Vec3::new(0.0, 0.0, 1.0)).len() < 1e-12).unwrap().0;
    assert!((top_centre.z - 1.1).abs() < 1e-12);
    // Relax keeps a flat face flat.
    let r = df::mesh_filter(&c, Filter::Relax { factor: 0.5, iterations: 3 }, &Influence::all()).unwrap();
    assert_solid(&r);
    for (p, q) in c.verts.iter().zip(&r.verts) {
        if (p.z - 1.0).abs() < 1e-12 && p.x.abs() < 0.99 && p.y.abs() < 0.99 {
            assert!((q.z - 1.0).abs() < 1e-12, "{q:?}");
        }
    }
    let s = df::mesh_filter(&c, Filter::Sharpen { factor: 0.3, iterations: 1 }, &Influence::all()).unwrap();
    assert_solid(&s);
    assert!(s.verts.iter().map(|p| p.len()).fold(0.0, f64::fmax) > 3f64.sqrt() + 1e-3, "corners pushed out");
    // Smooth on everything is smooth_verts.
    let a = df::mesh_filter(&c, Filter::Smooth { factor: 0.5, iterations: 2 }, &Influence::all()).unwrap();
    let b = smooth_verts(&c, 0.5, 2).unwrap();
    for (p, q) in a.verts.iter().zip(&b.verts) {
        assert!((*p - *q).len() < 1e-12);
    }
    // On a selection only.
    let t = df::mesh_filter(&c, Filter::Inflate(0.1), &sel("top")).unwrap();
    assert_solid(&t);
    assert!((t.aabb().min.z + 1.0).abs() < 1e-12 && t.aabb().max.z > 1.05);
    assert!(df::mesh_filter(&c, Filter::Inflate(f64::NAN), &Influence::all()).is_err());
}
