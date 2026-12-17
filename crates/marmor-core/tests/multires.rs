//! Multiresolution stacks (parity backlog G14).

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::multires::Multires;
use marmor_core::ops::subsurf_catmull_clark;
use marmor_core::primitives::make_box;
use marmor_core::subsurf_limit::subsurf_limit;
use marmor_core::PolyMesh;

fn solid(m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.is_valid_solid(), "NM={} B={}", inv.non_manifold_edges, inv.boundary_edges);
}

fn max_diff(a: &PolyMesh, b: &PolyMesh) -> f64 {
    assert_eq!(a.verts.len(), b.verts.len());
    a.verts.iter().zip(&b.verts).map(|(p, q)| (*p - *q).len()).fold(0.0, f64::fmax)
}

#[test]
fn levels_match_catmull_clark_and_vertex_prefixes() {
    let b = make_box(2.0, 2.0, 2.0, 1);
    let st = Multires::new(&b, 3, false).unwrap();
    let top = st.mesh_at(3, 2).unwrap();
    solid(&top);
    assert_eq!(top.faces.len(), 6 * 64);
    // Blender's multires shows the limit surface: the same as subsurf(limit_surface=true), not
    // the plain Catmull-Clark positions (cube level 2: Blender 2.4511, plain CC 2.796).
    let lim = subsurf_limit(&b, 3, None, 2).unwrap();
    let bvh = marmor_core::bvh::TriBvh::build(&lim);
    let worst = top.verts.iter().map(|p| bvh.closest_point(*p).unwrap().dist).fold(0.0, f64::fmax);
    assert!(worst < 1e-9, "{worst}");
    assert!((top.signed_volume() - lim.signed_volume()).abs() < 1e-6);
    let l2 = st.mesh_at(2, 2).unwrap();
    let v2 = l2.signed_volume();
    assert!((v2 - 2.4511).abs() < 0.005, "level 2 volume {v2}");
    assert!((v2 - subsurf_catmull_clark(&b, 2, 2).signed_volume()).abs() > 0.3);
    // Level 0 is the cage itself; level 1's vertices are a prefix of level 3's.
    let l0 = st.mesh_at(0, 2).unwrap();
    assert_eq!(l0.verts, b.verts);
    // Level 1 has the vertex count of one subdivision and lies on the same limit surface.
    let l1 = st.mesh_at(1, 2).unwrap();
    assert_eq!(l1.verts.len(), 26);
    let lim1 = subsurf_limit(&b, 1, None, 2).unwrap();
    let b1 = marmor_core::bvh::TriBvh::build(&lim1);
    assert!(l1.verts.iter().all(|p| b1.closest_point(*p).unwrap().dist < 1e-9));
    // Simple mode keeps the cage's shape at every level.
    let sm = Multires::new(&b, 2, true).unwrap().mesh_at(2, 2).unwrap();
    assert!((sm.signed_volume() - 8.0).abs() < 1e-9);
}

#[test]
fn a_top_level_edit_survives_level_changes() {
    let b = make_box(2.0, 2.0, 2.0, 1);
    let mut st = Multires::new(&b, 3, false).unwrap();
    let mut top = st.mesh_at(3, 2).unwrap();
    // Sculpt: push the vertices near +x outward by a smooth bump.
    for p in top.verts.iter_mut() {
        let w = (-((p.x - 0.85).powi(2) + p.y * p.y + p.z * p.z) * 10.0).fexp();
        p.x += 0.2 * w;
    }
    let edited = top.clone();
    assert!(st.sync(&edited).unwrap());
    let low = st.mesh_at(1, 3).unwrap();
    let mut st2 = (**low.multires.as_ref().unwrap()).clone();
    assert!(!st2.sync(&low).unwrap(), "showing a level is not an edit");
    let back = st2.mesh_at(3, 4).unwrap();
    assert!(max_diff(&back, &edited) < 1e-9, "the detail is kept exactly");
    // The lower level shows the bump too, at its own vertices.
    let tip = low.verts.iter().map(|p| p.x).fold(f64::MIN, f64::fmax);
    assert!(tip > 0.85 + 0.15, "level 1 tip at {tip}");
    solid(&back);
}

#[test]
fn a_low_level_edit_reaches_the_top_and_cage_edits_carry_details() {
    let b = make_box(2.0, 2.0, 2.0, 1);
    let st = Multires::new(&b, 2, false).unwrap();
    // Edit at level 1: lift the vertex at the top face centre.
    let mut l1 = st.mesh_at(1, 2).unwrap();
    let c = (0..l1.verts.len()).max_by(|&i, &j| l1.verts[i].z.total_cmp(&l1.verts[j].z).then(l1.verts[j].x.abs().total_cmp(&l1.verts[i].x.abs()))).unwrap();
    let before_top = st.mesh_at(2, 2).unwrap();
    l1.verts[c].z += 0.25;
    let mut s1 = (**l1.multires.as_ref().unwrap()).clone();
    s1.sync(&l1).unwrap();
    let top = s1.mesh_at(2, 3).unwrap();
    // The same vertex moved by exactly the edit at the top level; its neighbours by half.
    assert!(((top.verts[c] - before_top.verts[c]).z - 0.25).abs() < 1e-9);
    assert!(top.signed_volume() > before_top.signed_volume());
    // Moving the cage moves the whole surface and keeps the detail's size.
    let mut cage = top.multires.as_ref().unwrap().mesh_at(0, 4).unwrap();
    for p in cage.verts.iter_mut() {
        *p += Vec3::new(3.0, 0.0, 0.0);
    }
    let mut s0 = (**cage.multires.as_ref().unwrap()).clone();
    s0.sync(&cage).unwrap();
    let moved = s0.mesh_at(2, 5).unwrap();
    let shift: Vec<f64> = moved.verts.iter().zip(&top.verts).map(|(a, b)| (*a - *b - Vec3::new(3.0, 0.0, 0.0)).len()).collect();
    assert!(shift.iter().all(|d| *d < 1e-9), "max {}", shift.iter().cloned().fold(0.0, f64::fmax));
}

#[test]
fn rebuild_recovers_the_cage_of_a_subdivided_mesh() {
    let b = make_box(2.0, 1.0, 1.0, 1);
    let fine = subsurf_catmull_clark(&b, 3, 2);
    let st = Multires::rebuild(&fine, 6, 3).unwrap();
    assert_eq!(st.levels, 3);
    assert_eq!(st.base.faces.len(), 6);
    let top = st.mesh_at(3, 4).unwrap();
    // The fitted cage reproduces the input surface (vertex order may differ: compare volume
    // and the closest distance of every vertex).
    assert!((top.signed_volume() - fine.signed_volume()).abs() < 1e-6);
    let bvh = marmor_core::bvh::TriBvh::build(&fine);
    let worst = top.verts.iter().map(|p| bvh.closest_point(*p).unwrap().dist).fold(0.0, f64::fmax);
    assert!(worst < 1e-6, "{worst}");
    // The recovered cage is the original box; the plain-CC input differs from the limit surface
    // multires shows, so it is kept as a small displacement.
    for w in &b.verts {
        let d = st.base.verts.iter().map(|c| (*c - *w).len()).fold(f64::MAX, f64::fmin);
        assert!(d < 1e-7, "corner {w:?} off by {d}");
    }
    assert!(st.max_displacement() > 1e-3 && st.max_displacement() < 0.1);
    // A limit-surface input is recovered with no displacement at all.
    let fine_l = subsurf_limit(&b, 3, None, 2).unwrap();
    let st_l = Multires::rebuild(&fine_l, 6, 3).unwrap();
    assert_eq!(st_l.levels, 3);
    assert!(st_l.max_displacement() < 1e-6, "{}", st_l.max_displacement());
    for w in &b.verts {
        let d = st_l.base.verts.iter().map(|c| (*c - *w).len()).fold(f64::MAX, f64::fmin);
        assert!(d < 1e-7, "limit corner {w:?} off by {d}");
    }
    // A mesh that is not a subdivision is refused.
    assert!(Multires::rebuild(&b, 6, 3).is_err());
}

#[test]
fn unsubdivide_adds_a_lower_level() {
    let b = make_box(2.0, 2.0, 2.0, 1);
    let fine = subsurf_catmull_clark(&b, 3, 2);
    let st = Multires::rebuild(&fine, 1, 3).unwrap();
    assert_eq!((st.levels, st.base.faces.len()), (1, 96));
    let st2 = st.unsubdivide(4).unwrap();
    assert_eq!((st2.levels, st2.base.faces.len()), (2, 24));
    let a = st.mesh_at(1, 5).unwrap();
    let c = st2.mesh_at(2, 5).unwrap();
    assert!((a.signed_volume() - c.signed_volume()).abs() < 1e-6);
}

#[test]
fn unsubdividing_a_reshaped_mesh_takes_its_own_vertices() {
    // Blender's un-subdivide keeps the coarse vertices where they are (R_unsubdivide_cage:
    // a 1-level subdivided cube cast halfway to a sphere gives a cage 1.818 wide, volume 6.006).
    let mut m = marmor_core::mesh_tools::subdivide(&make_box(2.0, 2.0, 2.0, 1), 1, 1 << 20, 2).unwrap();
    for p in m.verts.iter_mut() {
        *p = *p * (0.5 + 0.5 * 1.2 / p.len());
    }
    let st = Multires::rebuild(&m, 1, 3).unwrap();
    assert_eq!((st.levels, st.base.faces.len()), (1, 6));
    for c in &st.base.verts {
        assert!(m.verts.iter().any(|v| (*v - *c).len() < 1e-12), "cage vertex {c:?} is not a mesh vertex");
    }
    let bb = st.base.aabb();
    assert!(bb.max.x - bb.min.x <= m.aabb().max.x - m.aabb().min.x + 1e-12);
    // Showing level 1 reproduces the input exactly (detail stored as displacement).
    let top = st.mesh_at(1, 4).unwrap();
    assert!((top.signed_volume() - m.signed_volume()).abs() < 1e-9);
    solid(&top);
}

#[test]
fn decimate_unsubdivide_undoes_triangle_splits() {
    // A UV sphere has triangle fans at the poles; `subdivide` splits each triangle into four
    // (three corner triangles around a centre triangle). Un-subdivide recovers the original
    // sphere exactly (Blender's heuristic stops at 3200 mixed faces on this case).
    let sp = marmor_core::primitives::make_sphere(1.0, 32, 16, 1);
    let tris = sp.faces.iter().filter(|f| f.verts.len() == 3).count();
    assert!(tris > 0);
    let fine = marmor_core::mesh_tools::subdivide(&sp, 2, 1 << 20, 2).unwrap();
    assert_eq!(fine.faces.len(), sp.faces.len() * 16);
    let (back, rep) = marmor_core::facetools::unsubdivide(&fine, 2).unwrap();
    assert_eq!((rep.changed, back.faces.len(), back.verts.len()), (2, sp.faces.len(), sp.verts.len()));
    assert_eq!(back.faces.iter().filter(|f| f.verts.len() == 3).count(), tris);
    solid(&back);
    assert!((back.signed_volume() - sp.signed_volume()).abs() < 1e-9);
    for v in &back.verts {
        assert!(sp.verts.iter().any(|w| (*v - *w).len() < 1e-12));
    }
    // Multires levels are quads only: a triangle split is not a level to rebuild.
    assert!(Multires::rebuild(&fine, 2, 3).is_err());
}

#[test]
fn a_changed_topology_is_detected() {
    let b = make_box(2.0, 2.0, 2.0, 1);
    let st = Multires::new(&b, 1, false).unwrap();
    let mut m = st.mesh_at(1, 2).unwrap();
    let mut s = (**m.multires.as_ref().unwrap()).clone();
    m.faces.pop();
    m.verts.push(Vec3::ZERO);
    assert!(s.sync(&m).is_err());
}
