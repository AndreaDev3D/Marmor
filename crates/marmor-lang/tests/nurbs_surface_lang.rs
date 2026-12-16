//! `nurbs_surface(...)` in Marmor-Pipe, thickened with `sheet()`.

use marmor_core::invariants::MeshInvariants;
use marmor_core::scene::Scene;
use marmor_lang::pipeline::eval_pipe;

#[test]
fn nurbs_patch_and_closed_hull_build_as_solids() {
    let mut s = Scene::new();
    eval_pipe(
        &mut s,
        r#"
net = [[(c, r, 0.4 * sin(pi * c / 3) * sin(pi * r / 3)) for c in range(4)] for r in range(4)]
panel = sheet(nurbs_surface(net, degree=3, segs=(16, 12)), t=0.03)
hull = sheet(nurbs_surface([[(cos(2*pi*i/8), 0.6*sin(2*pi*i/8), 0.5 * k) for i in range(8)] for k in range(3)], degree=(3, 2), segs=(32, 8), closed=true), t=0.02, closed=true)
"#,
    )
    .unwrap();
    for name in ["panel", "hull"] {
        let m = s.get_part(name).expect(name);
        let inv = MeshInvariants::compute(m);
        assert!(inv.watertight && inv.non_manifold_edges == 0, "{name}: {inv:?}");
    }
}

#[test]
fn nurbs_surface_errors_name_the_problem() {
    let mut s = Scene::new();
    let err = eval_pipe(&mut s, "p = sheet(nurbs_surface([[(0,0,0),(1,0,0)],[(0,1,0)]]), t=0.1)").unwrap_err();
    assert!(err.contains("expected 2"), "{err}");
    let err = eval_pipe(&mut s, "p = sheet(nurbs_surface([[(0,0,0),(1,0,0)],[(0,1,0),(1,1,0)]], weights=[[1,1]]), t=0.1)")
        .unwrap_err();
    assert!(err.contains("shape"), "{err}");
}
