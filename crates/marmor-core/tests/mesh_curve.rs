//! Mesh to curve (parity backlog C7): boundary loops, plane sections and edge chains as paths.

use marmor_core::fmath::Fmath;
use marmor_core::math::Vec3;
use marmor_core::mesh_curve::{boundary_paths, edge_paths, section_paths};
use marmor_core::path::{is_closed, path_length};
use marmor_core::primitives::{make_box, make_cylinder, make_pipe};
use marmor_core::selector::EdgeSelector;
use marmor_core::surface::make_grid;
use std::f64::consts::PI;

fn area_xy(p: &[Vec3]) -> f64 {
    p.windows(2).map(|w| w[0].x * w[1].y - w[1].x * w[0].y).sum::<f64>() * 0.5
}

#[test]
fn section_of_a_pipe_is_an_outer_loop_and_a_hole() {
    let pipe = make_pipe(2.0, 1.0, 4.0, 32, 1).expect("pipe");
    let loops = section_paths(&pipe, Vec3::Z, 0.3).expect("section");
    assert_eq!(loops.len(), 2);
    assert!(loops.iter().all(|l| is_closed(l)));
    let (outer, hole) = (&loops[0], &loops[1]);
    let poly = |r: f64| 0.5 * 32.0 * r * r * (2.0 * PI / 32.0).fsin();
    assert!((area_xy(outer) - poly(2.0)).abs() < 1e-9, "outer CCW, area {}", area_xy(outer));
    assert!((area_xy(hole) + poly(1.0)).abs() < 1e-9, "hole CW, area {}", area_xy(hole));
    assert!(outer.iter().all(|p| (p.z - 0.3).abs() < 1e-12));
}

#[test]
fn section_along_any_plane() {
    let b = make_box(2.0, 2.0, 2.0, 1);
    // Diagonal plane x + z = 0 through the centre: a 2 x 2*sqrt(2) rectangle.
    let loops = section_paths(&b, Vec3::new(1.0, 0.0, 1.0), 0.0).expect("section");
    assert_eq!(loops.len(), 1);
    assert!((path_length(&loops[0]) - (4.0 + 4.0 * 2f64.sqrt())).abs() < 1e-9, "{}", path_length(&loops[0]));
    assert!(section_paths(&b, Vec3::Z, 5.0).expect("miss").is_empty());
    assert!(section_paths(&b, Vec3::ZERO, 0.0).is_err());
}

#[test]
fn boundary_loops_of_a_surface() {
    let g = make_grid(4.0, 2.0, 4, 2, 1).expect("grid");
    let loops = boundary_paths(&g);
    assert_eq!(loops.len(), 1);
    assert!(is_closed(&loops[0]));
    assert!((path_length(&loops[0]) - 12.0).abs() < 1e-12);
    assert!(boundary_paths(&make_box(1.0, 1.0, 1.0, 1)).is_empty());
}

#[test]
fn selected_edges_chain_into_paths() {
    let c = make_cylinder(1.0, 2.0, 24, 1);
    let top = EdgeSelector::parse_simple("top_rim").expect("selector");
    let paths = edge_paths(&c, &top).expect("edges");
    assert_eq!(paths.len(), 1);
    assert!(is_closed(&paths[0]) && paths[0].len() == 25);
    assert!((path_length(&paths[0]) - 48.0 * (PI / 24.0).fsin()).abs() < 1e-9);
    // Vertical box edges are four separate open chains.
    let b = make_box(1.0, 1.0, 3.0, 1);
    let v = edge_paths(&b, &EdgeSelector::parse_simple("vertical").expect("selector")).expect("edges");
    assert_eq!(v.len(), 4);
    assert!(v.iter().all(|p| p.len() == 2 && (path_length(p) - 3.0).abs() < 1e-12));
    assert!(edge_paths(&b, &EdgeSelector::parse_simple("z>10").expect("selector")).is_err());
}

