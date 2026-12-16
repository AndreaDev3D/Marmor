//! `displace` and `set_position` (parity backlog D2, N2).

use marmor_core::deformers::{self as df, Direction, DisplaceOpts, Influence, TexSpace, TextureOpts};
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::noise::{self as nz, Texture};
use marmor_core::selection::VertSelector;
use marmor_core::PolyMesh;

const BUDGET: usize = 1_000_000;

fn grid() -> PolyMesh {
    marmor_core::surface::make_grid(2.0, 2.0, 16, 16, 1).expect("test fixture is valid")
}

fn tex(name: &str, scale: f64) -> TextureOpts {
    TextureOpts { texture: Texture::parse(name).expect("test fixture is valid"), scale, space: TexSpace::Local, seed: 0 }
}

fn assert_solid(m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.watertight && inv.non_manifold_edges == 0 && inv.boundary_edges == 0 && inv.consistent_winding, "{inv:?}");
    assert!(m.signed_volume() > 0.0);
}

#[test]
fn grid_follows_the_texture_exactly() {
    let g = grid();
    let opts = DisplaceOpts { strength: 0.3, direction: Direction::Axis(Vec3::Z), ..Default::default() };
    let t = tex("clouds", 2.0);
    let out = df::displace(&g, &opts, &t, BUDGET, 2).unwrap();
    assert!(out.surface, "a surface stays a surface");
    let c = g.aabb().center();
    let mut moved = 0;
    for (p, q) in g.verts.iter().zip(&out.verts) {
        let want = 0.3 * (t.texture.sample((*p - c) * 2.0, 0) - 0.5);
        assert!((q.z - p.z - want).abs() < 1e-6);
        assert_eq!((q.x, q.y), (p.x, p.y));
        if want.abs() > 1e-3 {
            moved += 1;
        }
    }
    assert!(moved > 100, "only {moved} vertices moved");
    let inv = MeshInvariants::compute(&out);
    assert_eq!(inv.non_manifold_edges, 0);
    assert!(inv.consistent_winding);
    // Same input, same bits.
    let again = df::displace(&g, &opts, &t, BUDGET, 2).unwrap();
    assert!(out.verts.iter().zip(&again.verts).all(|(a, b)| a.x.to_bits() == b.x.to_bits() && a.z.to_bits() == b.z.to_bits()));
}

#[test]
fn solid_displaced_along_normals_stays_valid() {
    let b = marmor_core::primitives::make_box(2.0, 2.0, 2.0, 1);
    let opts = DisplaceOpts { strength: 0.2, subdivs: 3, ..Default::default() };
    let out = df::displace(&b, &opts, &tex("voronoi", 3.0), BUDGET, 2).unwrap();
    assert_solid(&out);
    assert!(!out.surface);
    // Bent quads stay quads (as in Blender); they used to be split into two triangles each.
    assert_eq!(out.faces.len(), 6 * 64, "3 levels of subdivision, every quad kept");
    // Every vertex moved along its normal by strength * (f1 - 0.5).
    let bb = out.aabb();
    assert!(bb.size().x > 1.9 && bb.size().x < 2.4, "{bb:?}");
}

#[test]
fn midlevel_and_random_texture() {
    // midlevel 0: random texture only pushes outward.
    let g = grid();
    let opts = DisplaceOpts { strength: 0.1, midlevel: 0.0, direction: Direction::Axis(Vec3::Z), ..Default::default() };
    let out = df::displace(&g, &opts, &tex("random", 1.0), BUDGET, 2).unwrap();
    assert!(out.verts.iter().all(|p| p.z >= 0.0 && p.z < 0.1 + 1e-12));
    let mean = out.verts.iter().map(|p| p.z).sum::<f64>() / out.verts.len() as f64;
    assert!((mean - 0.05).abs() < 0.01, "mean {mean}");
}

#[test]
fn selection_limits_the_displacement() {
    let g = grid();
    let opts = DisplaceOpts {
        strength: 0.5,
        direction: Direction::Axis(Vec3::Z),
        influence: Influence { sel: Some(VertSelector::parse_simple("x>0.5").unwrap()), ..Default::default() },
        ..Default::default()
    };
    let out = df::displace(&g, &opts, &tex("noise", 3.0), BUDGET, 2).unwrap();
    for (p, q) in g.verts.iter().zip(&out.verts) {
        if p.x <= 0.5 {
            assert_eq!(p, q, "unselected vertex moved");
        }
    }
    assert!(g.verts.iter().zip(&out.verts).any(|(p, q)| p.x > 0.5 && (q.z - p.z).abs() > 1e-3));
    // An empty selection is an error.
    let bad = DisplaceOpts { influence: Influence { sel: Some(VertSelector::parse_simple("x>5").unwrap()), ..Default::default() }, ..opts };
    assert!(df::displace(&g, &bad, &tex("noise", 3.0), BUDGET, 2).unwrap_err().contains("matched no vertex"));
}

#[test]
fn local_space_moves_with_the_part_global_does_not() {
    // Local space is measured from the part origin (Blender's object space): a whole-part move
    // carries the texture along, a geometry edit that leaves the origin behind does not.
    let mut g2 = grid();
    g2.translate_object(Vec3::new(3.7, 0.0, 0.0));
    let opts = DisplaceOpts { strength: 0.3, direction: Direction::Axis(Vec3::Z), ..Default::default() };
    let a = df::displace(&grid(), &opts, &tex("noise", 2.0), BUDGET, 2).unwrap();
    let b = df::displace(&g2, &opts, &tex("noise", 2.0), BUDGET, 2).unwrap();
    assert!(a.verts.iter().zip(&b.verts).all(|(p, q)| (p.z - q.z).abs() < 1e-12));
    let mut g3 = grid();
    g3.translate(Vec3::new(3.7, 0.0, 0.0));
    let e = df::displace(&g3, &opts, &tex("noise", 2.0), BUDGET, 2).unwrap();
    assert!(a.verts.iter().zip(&e.verts).any(|(p, q)| (p.z - q.z).abs() > 1e-3));
    let glob = TextureOpts { space: TexSpace::Global, ..tex("noise", 2.0) };
    let c = df::displace(&g2, &opts, &glob, BUDGET, 2).unwrap();
    assert!(a.verts.iter().zip(&c.verts).any(|(p, q)| (p.z - q.z).abs() > 1e-3));
}

#[test]
fn folding_and_bad_input_are_refused() {
    let b = marmor_core::primitives::make_box(1.0, 1.0, 1.0, 1);
    let opts = DisplaceOpts { strength: 40.0, subdivs: 2, ..Default::default() };
    let e = df::displace(&b, &opts, &tex("random", 5.0), BUDGET, 2).unwrap_err();
    assert!(e.contains("passes through itself") || e.contains("inside out") || e.contains("collapsed"), "{e}");
    let zero = DisplaceOpts { direction: Direction::Axis(Vec3::ZERO), ..Default::default() };
    assert!(df::displace(&b, &zero, &tex("noise", 1.0), BUDGET, 2).unwrap_err().contains("non-zero"));
    assert!(df::displace(&b, &DisplaceOpts::default(), &tex("noise", 0.0), BUDGET, 2).unwrap_err().contains("scale"));
}

#[test]
fn displace_with_and_set_position_callbacks() {
    // displace_with: value = x, midlevel 0 -> z offset = strength * x.
    let g = grid();
    let opts = DisplaceOpts { strength: 0.1, midlevel: 0.0, direction: Direction::Axis(Vec3::Z), ..Default::default() };
    let out = df::displace_with(&g, &opts, BUDGET, 2, |c| Ok(c.pos.x)).unwrap();
    for (p, q) in g.verts.iter().zip(&out.verts) {
        assert!((q.z - 0.1 * p.x).abs() < 1e-6);
    }
    // set_position_with: a sine bump in z, half strength on a falloff.
    let out = df::set_position_with(&g, 0, &Influence::all(), BUDGET, 2, |c| {
        Ok(Vec3::new(c.pos.x, c.pos.y, 0.2 * nz::det_sin(c.pos.x * 2.0)))
    })
    .unwrap();
    for (p, q) in g.verts.iter().zip(&out.verts) {
        assert!((q.z - 0.2 * nz::det_sin(p.x * 2.0)).abs() < 1e-6);
    }
    // Errors from the callback propagate.
    let e = df::set_position_with(&g, 0, &Influence::all(), BUDGET, 2, |_| Err("boom".to_string())).unwrap_err();
    assert_eq!(e, "boom");
    // Normals are unit and outward on a box.
    let b = marmor_core::primitives::make_box(1.0, 1.0, 1.0, 1);
    let out = df::set_position_with(&b, 0, &Influence::all(), BUDGET, 2, |c| {
        assert!((c.normal.len() - 1.0).abs() < 1e-6 && c.normal.dot(c.pos) > 0.0);
        Ok(c.pos + c.normal * 0.1)
    })
    .unwrap();
    assert_solid(&out);
    assert!(out.signed_volume() > 1.2);
}
