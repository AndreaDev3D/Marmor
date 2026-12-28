//! `add([a, b, c])` and `cut([a, b, c])`, and plates that hover a rounding error over the face they
//! are meant to lie on.

use marmor_core::math::Vec3;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};

fn eval(script: &str) -> Result<Scene, String> {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, script)?;
    if obs.ok { Ok(s) } else { Err(obs.text) }
}

fn ok(script: &str) -> Scene {
    eval(script).unwrap_or_else(|e| panic!("{script}\n{e}"))
}

/// Volume, loose pieces and faces of a part.
fn facts(s: &Scene, part: &str) -> (f64, usize, usize) {
    let m = s.get_part(part).expect("the part");
    (m.signed_volume(), marmor_core::shell_contact::shells(m).1, m.faces.len())
}

const KIT: &str = "
_base = box(2, 1, 0.2) | mat(\"steel\", color=\"#8899AA\", metallic=1, roughness=0.3)
_a = box(0.3, 0.3, 0.1, at=(-0.6, 0, 0.15))
_b = cyl(0.15, 0.1, 24, at=(0, 0, 0.15))
_c = box(0.3, 0.3, 0.1, at=(0.6, 0, 0.15)) | bevel(vertical, 0.05, 2)
";

#[test]
fn a_list_of_parts_is_the_chain_in_one_call() {
    let s = ok(&format!(
        "{KIT}
chain = _base | add(_a) | add(_b) | add(_c)
list = _base | add([_a, _b, _c])
named = _base | add(other=[_a, _b, _c])
call = add([_base, _a, _b, _c])
two = add(_base, [_a, _b, _c])
loop = _base | add([box(0.1, 0.1, 0.1, at=(-0.8 + 0.2*i, 0, 0.15)) for i in range(9)])
row = _base | add(box(0.1, 0.1, 0.1), at=[(-0.8 + 0.2*i, 0, 0.15) for i in range(9)])
none = _base | add([])
both = _base | add([_a, _a | move(1.2, 0, 0)], at=[(0, 0.3, 0), (0, -0.3, 0)])"
    ));
    let chain = facts(&s, "chain");
    for part in ["list", "named", "call", "two"] {
        let f = facts(&s, part);
        assert!((f.0 - chain.0).abs() < 1e-12 && f.1 == 1, "{part}: {f:?}, the chain {chain:?}");
    }
    assert_eq!(facts(&s, "loop"), facts(&s, "row"));
    assert!((facts(&s, "none").0 - 0.4).abs() < 1e-12);
    let both = facts(&s, "both");
    assert!((both.0 - (0.4 + 4.0 * 0.009)).abs() < 1e-9 && both.1 == 1, "{both:?}");
}

#[test]
fn a_list_of_cutters_keeps_tags_and_colours() {
    let s = ok(&format!(
        "{KIT}
_holes = [cyl(0.05 + 0.02*i, 1, 24, at=(-0.6 + 0.4*i, 0, 0)) for i in range(4)]
list = _base | cut(_holes)
chain = _base | cut(cyl(0.05, 1, 24, at=(-0.6, 0, 0))) | cut(cyl(0.07, 1, 24, at=(-0.2, 0, 0))) | cut(cyl(0.09, 1, 24, at=(0.2, 0, 0))) | cut(cyl(0.11, 1, 24, at=(0.6, 0, 0)))
own = _base | add([_a | mat(\"red\", color=\"#FF0000\"), _b | mat(\"blue\", color=\"#0000FF\")], material_mode=\"transfer\")"
    ));
    assert!((facts(&s, "list").0 - facts(&s, "chain").0).abs() < 1e-12);
    let cut = s.get_part("list").unwrap();
    assert_eq!(cut.faces.iter().filter(|f| f.tags.iter().any(|t| t == "bool:cut")).count(), 4 * 24);
    let own = s.get_part("own").unwrap();
    let names: Vec<&str> = own.materials.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["steel", "red", "blue"]);
    for (slot, at) in [(1, Vec3::new(-0.6, 0.0, 0.2)), (2, Vec3::new(0.0, 0.0, 0.2))] {
        let f = (0..own.faces.len()).min_by(|&a, &b| (own.face_centroid(a) - at).len().total_cmp(&(own.face_centroid(b) - at).len())).unwrap();
        assert_eq!(own.faces[f].mat_id, slot);
    }
}

#[test]
fn a_part_of_a_list_waits_for_its_neighbours() {
    // The first block meets the base only along an edge; its neighbours fill the corner.
    let script = |first: &str| format!("_q = box(1, 1, 1)\na = _q | add([{first}])");
    let s = ok(&script("_q | move(1, 1, 0), _q | move(1, 0, 0), _q | move(0, 1, 0)"));
    let a = facts(&s, "a");
    assert!((a.0 - 4.0).abs() < 1e-12 && a.1 == 1, "{a:?}");
    let e = eval(&script("_q | move(1, 0, 0), _q | move(-1, 1, 0)")).expect_err("one edge");
    assert!(e.contains("item 2 of the list") && e.contains("along an edge"), "{e}");
}

#[test]
fn a_wrong_list_says_what_is_wrong() {
    for (call, want) in [
        ("_base | add([_a, 3])", "item 2 of the list: expected mesh"),
        ("_base | intersect([_a, _b])", "takes one part, not a list"),
        ("add([])", "the list is empty"),
        ("_base | add([_a, plane(1, 1)])", "open surface"),
        ("cut([_base, _a])", "cut(part, [a, b])"),
        // A part more in other= was dropped without a word.
        ("add([_base, _a], other=_b)", "several go in a list: add([b, c])"),
        ("_base | add(_a, other=_b)", "several go in a list: add([b, c])"),
        ("_base | intersect(_a, other=_b)", "intersect(add([b, c]))"),
    ] {
        let e = eval(&format!("{KIT}\nx = {call}")).expect_err(call);
        assert!(e.contains(want), "{call}: {e}");
    }
}

/// A plate on a base, both turned, with a gap no one meant: one solid, whatever the gap.
#[test]
fn a_plate_that_hovers_by_a_rounding_error_joins() {
    for gap in ["0", "1e-9", "5e-8", "1e-7", "1e-6", "1e-5", "1.9e-5", "-1e-6"] {
        for (base, plate) in [
            ("box(1, 1, 0.1)", "box(1, 1, 0.1)"),
            ("box(1, 1, 0.1) | bevel(all, 0.01, 2)", "box(0.5, 0.5, 0.1) | bevel(all, 0.01, 2) | move(0.1, 0, 0)"),
            ("cyl(0.5, 0.1, 48)", "cyl(0.5, 0.1, 48)"),
            ("box(1, 1, 0.1) | cut(cyl(0.2, 1, 32))", "box(0.7, 0.7, 0.1) | subdivide(2) | move(0.3, 0.2, 0)"),
        ] {
            let s = ok(&format!(
                "_p = {plate} | move(0, 0, 0.1 + {gap}) | rot(31, 17, 5)
_q = {base} | rot(31, 17, 5)
a = _q | add(_p)
b = _q | add({plate} | rot(31, 17, 5), at={})",
                place(0.1 + gap.parse::<f64>().unwrap())
            ));
            for part in ["a", "b"] {
                let f = facts(&s, part);
                let sum: f64 = [base, plate].iter().map(|p| facts(&ok(&format!("x = {p}")), "x").0).sum();
                assert!(f.1 == 1 && (f.0 - sum).abs() < 2e-5, "{gap}, {base} + {plate}, {part}: {f:?}, {sum}");
            }
        }
    }
}

/// `(0, 0, z)` turned by `rot(31, 17, 5)`, written out.
fn place(z: f64) -> String {
    let p = Vec3::new(0.0, 0.0, z).mul_mat3(&Vec3::euler_xyz_deg_matrix(31.0, 17.0, 5.0));
    format!("({:?}, {:?}, {:?})", p.x, p.y, p.z)
}

#[test]
fn hairline_gaps_close_one_by_one_and_real_gaps_stay() {
    // Four studs, each written with its own rounding error, one of them on its neighbour.
    let s = ok("
_b = box(2, 1, 0.2)
_s = box(0.2, 0.2, 0.1)
a = _b | add([_s | move(-0.6, 0, 0.150003), _s | move(0, 0, 0.150001), _s | move(0.6, 0, 0.15), _s | move(0.6, 0, 0.250004)])
corner = box(1, 1, 0.1) | add(box(0.1, 1, 1, at=(-0.45, 0, 0.55))) | add(box(0.3, 0.3, 0.3, at=(-0.249998, 0, 0.200003)))
gap = _b | add(_s | move(0, 0, 0.1501))
bolt = box(100, 100, 1) | add(cyl(0.05, 0.05, 16, at=(3, 4, 0.525001)))");
    assert_eq!(facts(&s, "a").1, 1);
    assert_eq!(facts(&s, "corner").1, 1);
    assert!((facts(&s, "corner").0 - (0.1 + 0.1 + 0.027)).abs() < 1e-9);
    assert_eq!(facts(&s, "gap").1, 2, "a gap of 0.1 mm is a gap");
    assert_eq!(facts(&s, "bolt").1, 1);
    // What is hard-edged on the stud stays so on the joined part, though the stud moved.
    let s = ok("a = sphere(0.5) | smooth(180) | cut(box(2, 2, 1, at=(0, 0, 0.8))) | add(box(0.2, 0.2, 0.2, at=(0, 0, 0.400004)))");
    let m = s.get_part("a").unwrap();
    let sharp = marmor_core::marks::edge_marks(m, marmor_core::marks::EdgeMark::Sharp);
    assert!(sharp.iter().filter(|(i, j)| m.verts[*i].z > 0.45 && m.verts[*j].z > 0.45).count() >= 4, "{}", sharp.len());
}

#[test]
fn join_takes_a_list_first() {
    let s = ok(&format!(
        "{KIT}
pipe = _a | join([_b, _c])
list = join([_a, _b, _c])
two = join([_a, _b], _c)
many = join([_a | move(x, 0, 0) for x in range(4)])
"
    ));
    assert_eq!(facts(&s, "pipe"), facts(&s, "list"));
    assert_eq!(facts(&s, "pipe"), facts(&s, "two"));
    assert_eq!(facts(&s, "many").1, 4);
    // Every part keeps its materials, so the word that `add` needs for it may stand here too.
    let s = ok(&format!("{KIT}\np = _a | mat(\"x\") | join(_b | mat(\"y\"), material_mode=\"transfer\")\n"));
    assert_eq!(s.get_part("p").expect("p").materials.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["x", "y"]);
    let e = eval("a = box(1) | join(box(1, at=(3,0,0)), material_mode=\"index\")").expect_err("the other way");
    assert!(e.contains("keeps its own materials"), "{e}");
    let e = eval("a = join([1, 2])").expect_err("no parts");
    assert!(e.contains("requires target mesh as first argument"), "{e}");
}

#[test]
fn each_part_of_a_list_closes_its_own_gap_at_every_place() {
    let studs = "_b = box(2, 1, 0.2)\n_s = box(0.2, 0.2, 0.1)\n";
    let list = "[_s | move(-0.6, 0, 0.15001), _s | move(0.6, 0, 0.15002), _s | move(0, 0, 0.15)]";
    for (call, count) in [(format!("add({list}, at=(0, 0, 0))"), 3.0), (format!("add({list}, at=[(0, 0.3, 0), (0, -0.3, 0.00001)])"), 6.0), (format!("add({list})"), 3.0)] {
        let s = ok(&format!("{studs}p = _b | {call}"));
        let (volume, pieces, _) = facts(&s, "p");
        assert_eq!(pieces, 1, "{call}: a stud hovers");
        assert!((volume - 0.4 - count * 0.004).abs() < 1e-6, "{call}: {volume}");
    }
}

#[test]
fn a_list_and_one_more_part_and_errors_that_count_from_one() {
    let s = ok(&format!(
        "{KIT}
all = add([_base, _a, _b, _c])
last = add([_base, _a], add([_b, _c]))
more = add([_base, _a], [_b, _c])
placed = add([_base, _a], box(0.3, 0.3, 0.1), at=[(0, 0, 0.15), (0.6, 0, 0.15)])
one = add([_base], _a)"
    ));
    let all = facts(&s, "all");
    assert!([facts(&s, "last"), facts(&s, "more")].iter().all(|f| f.1 == 1 && (f.0 - all.0).abs() < 1e-9), "{all:?}");
    assert!((facts(&s, "placed").0 - (0.4 + 3.0 * 0.009)).abs() < 1e-9, "at= moves the part after the list");
    assert!((facts(&s, "one").0 - 0.409).abs() < 1e-9);
    // The part that does not fit has the number it was written at.
    let far = "box(1, 1, 1, at=(5, 0, 0))";
    let corner = "box(1, 1, 1, at=(1, 1, 0))";
    for (call, item) in [
        ("add([box(1, 1, 1), 3, 4])".to_string(), 2),
        ("add([3, box(1, 1, 1)])".to_string(), 1),
        ("box(1, 1, 1) | add([box(1, 1, 1), 3])".to_string(), 2),
        (format!("add([box(1, 1, 1), {far}, {corner}])"), 3),
        (format!("box(1, 1, 1) | add([{far}, {corner}])"), 2),
        (format!("box(1, 1, 1) | add([{far}, {corner}], at=[(0, 0, 0), (0, 0, 9)])"), 2),
        (format!("box(1, 1, 1) | add([{far}, box(1, 1, 1, at=(0, 0, 1.00001)), {corner}], at=[(0, 0, 0), (0, 0, 9)])"), 3),
    ] {
        let e = eval(&format!("p = {call}")).err().unwrap_or_else(|| panic!("{call} passed"));
        assert!(e.contains(&format!("item {item} of the list")), "{call}: {e}");
    }
}
