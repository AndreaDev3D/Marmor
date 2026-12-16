//! Blender operator options added in the option-by-option audit: transform `axes=`, `mirror=`,
//! `projected=`; `smooth_verts` / `laplacian_smooth` `axes=`; `mark_sharp(angle=, extend=)`.
use marmor_core::marks::{edge_marks, EdgeMark};
use marmor_core::{PolyMesh, Scene};
use marmor_lang::{eval_script, Dialect};

fn run(script: &str) -> Scene {
    let mut s = Scene::new();
    eval_script(&mut s, Dialect::Pipe, script).unwrap_or_else(|e| panic!("script failed:\n{script}\nerr: {e}"));
    s
}

fn err(script: &str) -> String {
    let mut s = Scene::new();
    match eval_script(&mut s, Dialect::Pipe, script) {
        Err(e) => e,
        Ok(o) if !o.ok => o.text,
        Ok(_) => panic!("expected an error from:\n{script}"),
    }
}

fn part(s: &Scene, n: &str) -> PolyMesh {
    s.get_part(n).unwrap_or_else(|e| panic!("no part {n}: {e:?}")).as_ref().clone()
}

fn moved(a: &PolyMesh, b: &PolyMesh) -> Vec<usize> {
    (0..a.verts.len()).filter(|&i| (a.verts[i] - b.verts[i]).len() > 1e-9).collect()
}

#[test]
fn transform_axes_are_an_orientation_matrix() {
    let s = run("a = grid(2,2,4,4)\n\
                 b = a | transform(verts=\"x>0.4\", move=(0.3,0,0), axes=((0.866025403784,-0.5,0), (0.5,0.866025403784,0), (0,0,1)))\n\
                 c = a | transform(verts=\"x>0.4\", scale=(2,1,1), axes=((0.866025403784,-0.5,0), (0.5,0.866025403784,0), (0,0,1)))");
    let (a, b, c) = (part(&s, "a"), part(&s, "b"), part(&s, "c"));
    let m = moved(&a, &b);
    assert_eq!(m.len(), 10, "the columns at x = 0.5 and 1");
    for &i in &m {
        let d = b.verts[i] - a.verts[i];
        // Blender: the value is along the matrix's first row.
        assert!((d.x - 0.3 * 0.866025403784).abs() < 1e-9 && (d.y + 0.15).abs() < 1e-9 && d.z.abs() < 1e-12, "{d:?}");
    }
    // Scaling along a tilted axis moves the selected column off its line.
    assert!(!moved(&a, &c).is_empty());
    assert!(err("a = grid(2,2,4,4) | transform(verts=\"x>0.4\", move=(1,0,0), axes=((1,0,0), (1,1,0), (0,0,1)))").contains("perpendicular"));
}

#[test]
fn transform_mirror_moves_the_counterparts() {
    let s = run("a = grid(2,2,4,4)\nb = a | transform(verts=\"x>0.4\", move=(0.1,0,0.3), mirror=\"x\")");
    let (a, b) = (part(&s, "a"), part(&s, "b"));
    let m = moved(&a, &b);
    assert_eq!(m.len(), 20, "the selected columns and their mirror images");
    for &i in &m {
        let d = b.verts[i] - a.verts[i];
        let sx = a.verts[i].x.signum();
        assert!((d.x - 0.1 * sx).abs() < 1e-9 && (d.z - 0.3).abs() < 1e-9, "{d:?}");
    }
    assert!(err("a = grid(2,2,4,4) | transform(verts=\"x>0.4\", move=(1,0,0), mirror=\"w\")").contains("mirror"));
}

#[test]
fn transform_projected_falloff_ignores_depth() {
    let s = run("a = sphere(1) | delete(\"z<0\")\n\
                 b = a | transform(verts=\"z>0.999\", move=(0,0,0.2), falloff=1.2)\n\
                 c = a | transform(verts=\"z>0.999\", move=(0,0,0.2), falloff=1.2, projected=(0,0,1))");
    let (a, b, c) = (part(&s, "a"), part(&s, "b"), part(&s, "c"));
    let rim = |m: &PolyMesh| (0..a.verts.len()).filter(|&i| a.verts[i].z.abs() < 1e-9 && (m.verts[i] - a.verts[i]).len() > 1e-9).count();
    assert_eq!(rim(&b), 0, "the rim is 1.41 away in 3D, outside the radius");
    assert!(rim(&c) > 0, "seen along z the rim is 1 away, inside the radius");
}

#[test]
fn smoothing_axes_keep_the_other_coordinates() {
    let s = run("a = sphere(1) | delete(\"z<0\")\n\
                 b = a | smooth_verts(0.5, 3, sel=\"z>0.3\")\n\
                 c = a | smooth_verts(0.5, 3, sel=\"z>0.3\", axes=\"xy\")\n\
                 d = a | laplacian_smooth(0.5, 2, sel=\"z>0.3\", axes=\"z\")");
    let (a, b, c, d) = (part(&s, "a"), part(&s, "b"), part(&s, "c"), part(&s, "d"));
    assert!(!moved(&a, &c).is_empty() && !moved(&a, &d).is_empty());
    for i in 0..a.verts.len() {
        assert_eq!(c.verts[i].z, a.verts[i].z);
        assert!((c.verts[i].x - b.verts[i].x).abs() < 1e-12 && (c.verts[i].y - b.verts[i].y).abs() < 1e-12);
        assert_eq!((d.verts[i].x, d.verts[i].y), (a.verts[i].x, a.verts[i].y));
    }
    assert!(err("a = sphere(1) | smooth_verts(0.5, axes=\"q\")").contains("xyz"));
}

#[test]
fn mark_sharp_by_angle_extend_and_selection() {
    let s = run("a = cyl(1, 1, 12) | mark_sharp(\"all\")\n\
                 b = a | mark_sharp(angle=40, extend=true)\n\
                 c = a | mark_sharp(angle=40, extend=false)\n\
                 g = a | mark_sharp(angle=40)\n\
                 d = cyl(1, 1, 12) | mark_sharp(angle=40, edges=\"z>0.4\")\n\
                 e = cyl(1, 1, 12) | mark_sharp(verts=\"z>0.4\")");
    let n = |p: &str| edge_marks(&part(&s, p), EdgeMark::Sharp).len();
    let all = n("a");
    assert_eq!(n("b"), all, "extend=true keeps every mark");
    // 12 side edges between side quads (30 degrees) lose their mark; the 24 rim edges keep it.
    assert_eq!(n("c"), 24);
    assert_eq!(n("g"), 24, "no extend (Blender's default) is extend=false");
    assert_eq!(n("d"), 12, "only the top rim");
    assert_eq!(n("e"), 24, "Blender's Use Vertices: every edge touching a selected vertex (rim and sides)");
    assert!(err("a = cyl(1, 1, 12) | mark_sharp(\"all\", extend=false)").contains("extend"));
}
