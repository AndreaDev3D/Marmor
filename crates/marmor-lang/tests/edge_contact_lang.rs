//! Booleans whose result would touch itself only along an edge (comparison round 5, part 2):
//! the boolean used to close such a result by nudging the tool a few 1e-5 and kept the nudged
//! points (a micro neck, vertices off the true surfaces) with WT=ok. A result built on a nudged
//! tool is now put back on the true surfaces, and one that collapses there is refused naming the
//! contact. Every accepted result of grid-aligned boxes has every vertex on the grid.

use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(code: &str, strict: bool) -> Result<Scene, String> {
    let mut scene = Scene::new();
    scene.strict_manifold = strict;
    match eval_script(&mut scene, Dialect::Pipe, code) {
        Ok(obs) if obs.ok => Ok(scene),
        Ok(obs) => Err(obs.text),
        Err(e) => Err(e),
    }
}

fn refused(code: &str) -> String {
    for strict in [true, false] {
        if let Ok(s) = run(code, strict) {
            let m = s.get_part("a").expect("part a");
            panic!("{code} (strict {strict}) was accepted: {} vertices, e.g. {:?}", m.verts.len(), m.verts.first());
        }
    }
    run(code, true).err().unwrap_or_default()
}

/// Every vertex of part `a` lies on the 0.25 grid.
fn on_grid(code: &str) {
    let s = run(code, true).unwrap_or_else(|e| panic!("{code}: {e}"));
    let m = s.get_part("a").expect("part a");
    for p in &m.verts {
        for x in [p.x, p.y, p.z] {
            assert!((x * 4.0 - (x * 4.0).round()).abs() < 1e-9, "{code}: vertex {p:?} is off the grid");
        }
    }
}

#[test]
fn a_union_touching_along_an_edge_is_refused_naming_the_edge() {
    for (code, from, to) in [
        ("a = box() | add(box(at=(2, 2, 0)))", "(1.0000, 1.0000, -1.0000)", "(1.0000, 1.0000, 1.0000)"),
        ("a = box() | add(box(at=(2, 0, 2)))", "(1.0000, -1.0000, 1.0000)", "(1.0000, 1.0000, 1.0000)"),
        ("a = box() | add(box(1, 1, 1, at=(1.5, 0.5, 1.5)))", "(1.0000, 0.0000, 1.0000)", "(1.0000, 1.0000, 1.0000)"),
        ("a = box(2,2,2) | add(box(2,2,2,at=(2,2,0.5)))", "(1.0000, 1.0000, -0.5000)", "(1.0000, 1.0000, 1.0000)"),
    ] {
        let err = refused(code);
        assert!(err.contains("add: the parts meet along an edge"), "{code}: {err}");
        assert!(err.contains(from) && err.contains(to), "{code}: the edge {from} to {to} is not named: {err}");
        assert!(err.contains("separate parts"), "{code}: {err}");
    }
}

#[test]
fn the_same_contact_with_the_operands_swapped_or_batched_is_refused() {
    for code in [
        "a = box(at=(2, 2, 0)) | add(box())",
        "a = box() | add(box(), at=[(2, 2, 0)])",
        "a = box(1, 1, 1, at=[(0, 0, 0), (1, 1, 0)])",
    ] {
        let err = refused(code);
        assert!(err.contains("along an edge"), "{code}: {err}");
    }
}

/// Contacts that give a closed result pinched at a vertex (a corner, a cylinder lying on a face,
/// cuts leaving two pieces that meet at a point) are refused naming the point or the line, not
/// as a bare non-manifold result.
#[test]
fn point_and_line_contacts_are_refused_naming_the_place() {
    for (code, says) in [
        ("a = box() | add(box(at=(2, 2, 2)))", "at a point near (1.0000, 1.0000, 1.0000)"),
        ("a = box(at=(2, 2, 2)) | add(box())", "at a point near (1.0000, 1.0000, 1.0000)"),
        ("a = box() | add(box(), at=[(2, 2, 2)])", "at a point near (1.0000, 1.0000, 1.0000)"),
        ("a = box(1, 1, 1, at=[(0, 0, 0), (1, 1, 1)])", "at a point near (0.5000, 0.5000, 0.5000)"),
        ("a = box() | add(cyl(1, 2, at=(0, 2, 0)))", "(0.0000, 1.0000, -1.0000) to (0.0000, 1.0000, 1.0000)"),
        (
            "a = box() | cut(box(1,1,1, at=(0.5,0.5,-0.5))) | cut(box(1,1,1, at=(-0.5,-0.5,0.5))) | cut(box(1,1,3, at=(0.5,-0.5,0))) | cut(box(1,1,3, at=(-0.5,0.5,0)))",
            "at a point near (0.0000, 0.0000, 0.0000)",
        ),
        (
            "t = join(box(1,1,1, at=(0.5,0.5,0.5)), box(1,1,1, at=(-0.5,-0.5,-0.5)))\na = box() | intersect(t)",
            "at a point near (0.0000, 0.0000, 0.0000)",
        ),
    ] {
        let err = refused(code);
        assert!(err.contains(says) && err.contains("the solid touches itself"), "{code}: {err}");
        assert!(err.contains("keep them as separate parts"), "{code}: {err}");
    }
    // Cut and intersect with the same corner contact are exact: the part unchanged, nothing.
    on_grid("a = box() | cut(box(at=(2, 2, 2)))");
    assert!(run("a = box() | intersect(box(at=(2, 2, 2)))", true).is_err());
}

#[test]
fn cut_and_intersect_leaving_an_edge_contact_are_refused() {
    for code in [
        "a = box() | cut(box(1,1,3, at=(0.5,0.5,0))) | cut(box(1,1,3, at=(-0.5,-0.5,0)))",
        "a = box() | cut(box(1,1,1, at=(0.5,0.5,0.5))) | cut(box(1,1,1, at=(-0.5,-0.5,0.5)))",
        "a = box() | cut(box(1,1,3), at=[(0.5,0.5,0), (-0.5,-0.5,0)])",
        "a = box() | cut(box(0.5, 0.5, 2), at=[(-0.25, 0.25, 0.5), (0.25, -0.25, 0.5)])",
    ] {
        let err = refused(code);
        assert!(err.contains("cut: what remains would touch itself along an edge"), "{code}: {err}");
    }
    // The intersect of the comparison round (its tool was two prisms joined by add, which is now
    // refused itself): with the prisms joined as shells, the common part touches itself along the
    // z axis and is refused as non-manifold there.
    let err = refused("t = join(box(1,1,3, at=(0.5,0.5,0)), box(1,1,3, at=(-0.5,-0.5,0)))\na = box() | intersect(t)");
    assert!(err.contains("(0.000, 0.000, 0.000)"), "{err}");
    let err = refused("a = box(1,1,3, at=(0.5,0.5,0)) | add(box(1,1,3, at=(-0.5,-0.5,0)))");
    assert!(err.contains("along an edge from (0.0000, 0.0000, -1.5000) to (0.0000, 0.0000, 1.5000)"), "{err}");
}

#[test]
fn accepted_grid_box_booleans_keep_every_vertex_on_the_grid() {
    // Face contacts, flush pockets, tools touching a face from inside, overlaps.
    for code in [
        "a = box() | add(box(at=(2, 0, 0)))",
        "a = box() | add(box(1, 1, 1, at=(1.5, 0, 0)))",
        "a = box() | add(box(1, 1, 1.5, at=(0, 0, 0.25)))",
        "a = box() | add(box(at=(1, 1, 0)))",
        "a = box() | add(box(1, 1, 1, at=(1.5, 0, 0))) | add(box(1, 1, 1, at=(2.5, 0, 0)))",
        "a = box() | cut(box(1, 1, 1, at=(0.5, 0, 0.5)))",
        "a = box() | cut(box(1, 1, 1, at=(0, 0, 0.5)))",
        "a = box() | cut(box(1, 1, 1.5, at=(0, 0, 0.25)))",
        "a = box() | cut(box(1, 1, 3, at=(0.5, 0.5, 0)))",
        "a = box() | cut(box(1, 1, 1, at=(0.5, 0, 0.5))) | cut(box(1, 1, 1, at=(-0.5, 0, 0.5)))",
        "a = box() | intersect(box(at=(1, 1, 1)))",
        "a = box() | intersect(box(1, 1, 1.5, at=(0, 0, 0.25)))",
    ] {
        on_grid(code);
    }
}
