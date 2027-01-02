//! What an animal needs beyond a mesh: bodies of round cones, plates, formulas, a mouth that is
//! handed over shut and opens with its bone, eyelids that shut, and formula masks in the paint.

use marmor_core::attributes::{bones, point_weights};
use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::{PolyMesh, Scene};
use marmor_lang::{eval_script, Dialect};
use std::f64::consts::PI;

fn eval(src: &str) -> Result<Scene, String> {
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Pipe, src).map(|_| s)
}

fn run(src: &str) -> Scene {
    eval(src).unwrap_or_else(|e| panic!("{src}\n-> {e}"))
}

fn err(src: &str) -> String {
    eval(src).err().unwrap_or_else(|| panic!("no error: {src}"))
}

fn solid<'a>(s: &'a Scene, k: &str) -> &'a PolyMesh {
    let m = s.get_part(k).expect("part");
    let inv = MeshInvariants::compute(m);
    assert!(inv.is_valid_solid(), "{k}: NM={} B={}", inv.non_manifold_edges, inv.boundary_edges);
    m
}

#[test]
fn cones_are_balls_and_capsules() {
    let s = run("a = sdf_cones([(0,0,0,1, 0,0,0,1)]) | to_mesh(voxel=0.05, threshold=0)\nb = sdf_cones([(0,0,0,0.5, 0,0,2,0.5)]) | to_mesh(voxel=0.05, threshold=0)");
    let (ball, rod) = (solid(&s, "a").signed_volume(), solid(&s, "b").signed_volume());
    assert!((ball - 4.0 / 3.0 * PI).abs() < 0.03, "{ball}");
    assert!((rod - PI * (0.5 + 1.0 / 6.0)).abs() < 0.03, "{rod}");
}

#[test]
fn a_mirrored_body_is_the_same_on_both_sides_and_one_piece() {
    let s = run("a = sdf_cones([(0,0,0,0.6, 0,2,0,0.4), (0.3,0.4,-0.2,0.25, 1.2,0.4,-1,0.15, 0.2)], mirror=\"x\") | to_mesh(voxel=0.06, threshold=0)");
    let m = solid(&s, "a");
    let b = m.aabb();
    assert!((b.min.x + b.max.x).abs() < 1e-3 && b.max.x > 1.2, "{b:?}");
    assert_eq!(MeshInvariants::compute(m).components, 1);
}

#[test]
fn a_fine_box_gives_a_face_small_steps_and_keeps_one_closed_mesh() {
    let body = "sdf_cones([(-2,0,0,0.2, 2,0,0,0.2, 0.1), (0,0,0,0.5, 0,-0.8,0,0.3, 0.1)])";
    let s = run(&format!("a = {body} | to_mesh(voxel=0.1, threshold=0)\nb = {body} | to_mesh(voxel=0.1, threshold=0, fine=(-0.4,-1.2,-0.4, 0.4,-0.6,0.4, 0.025))\nc = {body} | to_mesh(voxel=0.025, threshold=0)"));
    let (plain, fine) = (solid(&s, "a"), solid(&s, "b"));
    let face = |m: &marmor_core::PolyMesh| m.verts.iter().filter(|v| v.y < -0.7).count();
    let tip = |m: &marmor_core::PolyMesh| m.verts.iter().filter(|v| v.x > 1.8).count();
    assert!(face(fine) > 10 * face(plain), "{} {}", face(fine), face(plain));
    assert!(tip(fine) < 8 * tip(plain), "{} {}", tip(fine), tip(plain));
    assert_eq!(MeshInvariants::compute(fine).components, 1);
    // big steps cut corners: the volume lies between the one of big steps everywhere and the one of small steps everywhere
    let v = [plain, fine, solid(&s, "c")].map(|m| m.signed_volume());
    assert!(v[0] < v[1] && v[1] < v[2] * 1.002, "{v:?}");
    assert!((fine.aabb().min.y + 1.1).abs() < 0.005, "{:?}", fine.aabb());
    assert!(err("a = sdf(box(1,1,1)) | to_mesh(voxel=0.1, fine=(0,0,0,1,1,1,0.05))").contains("for bodies"));
    assert!(err(&format!("a = {body} | to_mesh(voxel=0.1, fine=(0,0,0,1,1,1,0.5))")).contains("at most voxel"));
}

#[test]
fn a_cut_cone_makes_a_hole_and_squash_makes_it_flat() {
    let s = run("a = sdf_cones([(0,0,0,1, 0,0,0,1), (0,0,0.9,0.3, 0,0,1.2,0.3, 0.05, 1, -1)]) | to_mesh(voxel=0.05, threshold=0)\nb = sdf_cones([(0,0,0,1, 0,0,0,1, 0, 0.5)]) | to_mesh(voxel=0.05, threshold=0)");
    assert!(solid(&s, "a").aabb().max.z < 1.0 && solid(&s, "a").signed_volume() < 4.15);
    let b = solid(&s, "b").aabb();
    assert!((b.max.x - 0.5).abs() < 0.03 && (b.max.y - 1.0).abs() < 0.03, "{b:?}");
}

#[test]
fn a_plate_melts_into_the_body() {
    let s = run("fin = sdf_plates([(0,0,0.5), (0,1,1.6), (0,1.4,0.5)], 0.12, taper=0.05)\na = sdf_cones([(0,-1,0,0.6, 0,2,0,0.4)]) | sdf_union(fin, blend=0.2) | to_mesh(voxel=0.04, threshold=0)");
    let m = solid(&s, "a");
    assert_eq!(MeshInvariants::compute(m).components, 1);
    assert!((m.aabb().max.z - 1.6).abs() < 0.12, "{:?}", m.aabb());
    assert!(err("a = sdf_plates([(0,0,0), (0,1,0), (0,2,0)], 0.1) | to_mesh()").contains("one line"));
    assert!(err("a = sdf_plates([(0,0,0), (1,0,0), (1,1,0.9), (0,1,0)], 0.1) | to_mesh()").contains("not flat"));
}

#[test]
fn growth_reads_lists_and_other_formulas_of_the_script() {
    let s = run("RINGS = [(-0.5, 0.1), (0.5, 0.2)]\nONE = \"up * bump(z - at_, 0.12)\"\na = sdf_cones([(0,0,-1,0.5, 0,0,1,0.5)]) | sdf_displace(expr=\"sum(ONE for at_, up in RINGS)\", bound=0.25) | to_mesh(voxel=0.04, threshold=0)");
    let m = solid(&s, "a");
    let wide = |z: f64| m.verts.iter().filter(|v| (v.z - z).abs() < 0.03).fold(0.0f64, |w, v| w.fmax(v.x.fhypot(v.y)));
    assert!((wide(-0.5) - 0.6).abs() < 0.03 && (wide(0.5) - 0.7).abs() < 0.03 && (wide(0.0) - 0.5).abs() < 0.03, "{} {} {}", wide(-0.5), wide(0.5), wide(0.0));
}

#[test]
fn a_formula_says_what_it_does_not_know() {
    let body = "sdf_cones([(0,0,0,1, 0,0,0,1)])";
    assert!(err(&format!("a = {body} | sdf_displace(expr=\"0.1*foo\", bound=0.1) | to_mesh()")).contains("unknown name 'foo'"));
    assert!(err(&format!("a = {body} | sdf_displace(expr=\"0.1*nz\", bound=0.1) | to_mesh()")).contains("paint(expr=)"));
    assert!(err("a = box(1,1,1) | paint(\"#ff0000\", expr=\"smoothstep(0, 1)\")").contains("smoothstep(from, to, v)"));
}

/// Head along -y, jaw joint at the back.
const HEAD: &str = "skull = sdf_cones([(0,0,0,1, 0,-3,0,0.6, 0)])\nm = skull | sdf_mouth(hinge=(0,0.4,0), front=(0,-3.6,0), open=30, corner=1.2, wall=0.2, roof=0.25, floor=0.25, lip=0.05)\n";

#[test]
fn a_mesh_with_detail_adapts_by_itself_and_shuts_its_mouth() {
    let body = "sdf_cones([(0,0,0,1, 0,0,2,0.8, 0.1), (0.7,0,1,0.06, 1.6,0,1.2,0.03, 0.05)])";
    let s = run(&format!("a = {body} | to_mesh(voxel=0.2, detail=0.025, threshold=0)\nb = {body} | to_mesh(voxel=0.025, threshold=0)\n{HEAD}h = m | to_mesh(voxel=0.16, detail=0.04, threshold=0)"));
    let (a, b) = (solid(&s, "a"), solid(&s, "b"));
    assert_eq!(MeshInvariants::compute(a).components, 1);
    assert!((a.signed_volume() / b.signed_volume() - 1.0).abs() < 0.02, "{} {}", a.signed_volume(), b.signed_volume());
    assert!(a.faces.len() * 4 < b.faces.len(), "{} {}", a.faces.len(), b.faces.len());
    assert!((a.aabb().max.x - b.aabb().max.x).abs() < 0.02, "the thin arm keeps its tip");
    assert_eq!(MeshInvariants::compute(solid(&s, "h")).components, 1);
    let two = "sdf(box(1,1,1)) | sdf_union(sdf(box(0.15,0.15,0.15) | move(1,0,0)), blend=0)";
    let s = run(&format!("a = {two} | to_mesh(voxel=0.05, threshold=0)\nb = {two} | to_mesh(voxel=0.05, threshold=0, crumbs=0.3)\nc = {two} | to_mesh(voxel=0.05, threshold=0, crumbs=0.05)"));
    assert_eq!(["a", "b", "c"].map(|n| MeshInvariants::compute(solid(&s, n)).components), [2, 1, 2], "crumbs= also works on an even grid");
    assert!(err("a = sdf(box(1,1,1)) | to_mesh(voxel=0.1, detail=0.05)").contains("asked at any point"));
    assert!(err(&format!("a = {body} | to_mesh(voxel=0.1, detail=0.5)")).contains("at most voxel"));
}

#[test]
fn a_mouth_is_shut_and_holds_the_weights_to_open_it() {
    let s = run(&format!("{HEAD}a = m | to_mesh(voxel=0.05, threshold=0)\nb = skull | to_mesh(voxel=0.05, threshold=0)"));
    let (a, b) = (s.get_part("a").expect("a"), s.get_part("b").expect("b"));
    // Shut it has the outline of the plain head, and it is hollow.
    let (x, y) = (a.aabb(), b.aabb());
    assert!((x.min - y.min).len() < 0.1 && (x.max - y.max).len() < 0.1, "{x:?} {y:?}");
    assert!(a.signed_volume() < b.signed_volume() - 0.2, "{} {}", a.signed_volume(), b.signed_volume());
    let w = point_weights(a, "jaw").expect("jaw");
    let mean = |f: &dyn Fn(Vec3) -> bool| {
        let v: Vec<f64> = a.verts.iter().zip(&w).filter(|(p, _)| f(**p)).map(|(_, w)| *w).collect();
        v.iter().sum::<f64>() / v.len() as f64
    };
    assert!(mean(&|p| p.y < -2.0 && p.z < -0.3) > 0.99, "chin");
    assert!(mean(&|p| p.y < -2.0 && p.z > 0.3) < 0.01, "nose");
}

#[test]
fn the_jaw_bone_opens_the_mouth() {
    let s = run(&format!("{HEAD}a = m | to_mesh(voxel=0.05, threshold=0) | armature(bones=[(\"head\",(0,1,0),(0,-3,0)), (\"jaw\",(0,0.4,0),(0,-3,-0.3),\"head\")], weights=\"capsules\", radii=[1, 1], keep=\"jaw\") | pose(\"jaw\", (30,0,0), contact=true)"));
    let m = s.get_part("a").expect("a");
    let w = point_weights(m, "jaw").expect("jaw");
    let h = point_weights(m, "head").expect("head");
    assert!(w.iter().zip(&h).all(|(a, b)| (a + b - 1.0).abs() < 1e-4), "the head takes what the jaw leaves");
    assert!(m.aabb().min.z < -1.8, "{:?}", m.aabb());
}

#[test]
fn a_mouth_comes_last_and_explains_its_measures() {
    assert!(err(&format!("{HEAD}a = m | sdf_offset(0.01) | sdf_displace(expr=\"0.01\", bound=0.01) | to_mesh(voxel=0.1)")).contains("last step"));
    assert!(err("a = sdf(box(1,3,1)) | sdf_mouth(hinge=(0,1,0), front=(0,-1.5,0)) | to_mesh()").contains("holds a part"));
    assert!(err("a = sdf_cones([(0,0,0,1, 0,-3,0,0.6)]) | sdf_mouth(hinge=(0,0,0), front=(0,-3,0), corner=5) | to_mesh()").contains("corner"));
}

const EYE: &str = "at=(0.5,-0.8,0.3), r=0.3, look=(0.5,-0.8,0.2), corner=(-0.8,-0.5,-0.1)";

#[test]
fn eyelids_shut_without_touching_the_eyeball() {
    let s = run(&format!("face = sdf_cones([(0,0,0,1, 0,0,0,1)])\nlid = eyelids(face, {EYE})\nshut = lid | armature(bones=[(\"head\",(0,0,0),(0,0,1))] + eyelid_bones({EYE}), weights=\"none\")"));
    let m = solid(&s, "lid");
    let (up, low) = (point_weights(m, "lid_up").expect("up"), point_weights(m, "lid_low").expect("low"));
    assert!(up.iter().fold(0.0f64, |a, b| a.fmax(*b)) > 0.9 && low.iter().fold(0.0f64, |a, b| a.fmax(*b)) > 0.9);
    assert!(up.iter().zip(&low).all(|(a, b)| a * b == 0.0), "a vertex belongs to one lid");
    let at = Vec3::new(0.5, -0.8, 0.3);
    let skin = m.verts.iter().take(48 * 16).map(|p| (*p - at).len()).fold(f64::INFINITY, |a, b| a.fmin(b));
    assert!(skin > 0.28, "{skin}");
    assert_eq!(bones(s.get_part("shut").expect("shut")).len(), 3);
}

#[test]
fn paint_by_formula_colours_single_stripes() {
    // The second stripe is twice as wide as the first: together three times as many white pixels.
    let white = |mask: &str| {
        let s = run(&format!("ONE = [(-0.3, 0.05)]\nTWO = [(-0.3, 0.05), (0.2, 0.1)]\na = box(1,1,1) | mat(\"m\", \"#000000\") | paint(\"#ffffff\", expr=\"{mask}\") | bake(resolution=256)"));
        let m = s.get_part("a").expect("a");
        let maps = m.materials.iter().find_map(|m| m.maps.as_deref()).expect("maps");
        let img = maps.base_color.as_ref().and_then(|t| t.image()).expect("image");
        img.rgba.chunks_exact(4).filter(|p| p[0] > 200).count() as f64
    };
    let one = white("max(abs(z - h) < w for h, w in ONE) if abs(nz) < 0.5 else 0");
    let two = white("max(abs(z - h) < w for h, w in TWO) if abs(nz) < 0.5 else 0");
    assert!(one > 100.0 && (two / one - 3.0).abs() < 0.25, "{one} {two}");
}

/// A horn is laid out as one piece and its foot, cut on the side that faces away, in a plain bake
/// and at every level of a game model; without the mark it falls into many.
#[test]
fn a_horn_is_cut_open_once_on_the_hidden_side() {
    const HORN: &str = "a = tube([(0,0,0),(0,0,1),(0.1,0,3)], r=[0.5,0.6,0.02], segs=16) | mat(\"m\",\"#ffffff\") | paint(\"#ff0000\", expr=\"z > 1\")";
    let islands = |src: &str, part: &str| {
        let s = run(src);
        let m: &marmor_core::PolyMesh = s.get_part(part).expect(part);
        let list = marmor_core::marks::uv_islands(m);
        // Where edges are cut open, not counting the foot: mean x.
        let mut home = vec![0; m.faces.len()];
        list.iter().enumerate().for_each(|(i, l)| l.iter().for_each(|&f| home[f] = i));
        let cut: Vec<f64> = marmor_core::marks::edge_face_pairs(m)
            .into_iter()
            .filter(|(e, f, g, c)| {
                let (a, b) = (&m.faces[*f].uvs, &m.faces[*g].uvs);
                home[*f] == home[*g] && (a[c[0]] != b[c[2]] || a[c[1]] != b[c[3]]) && m.verts[e.0].z.fmax(m.verts[e.1].z) < 2.5
            })
            .map(|(e, ..)| 0.5 * (m.verts[e.0].x + m.verts[e.1].x))
            .collect();
        (list.len(), cut)
    };
    let hide = "| hide_seams(toward=(9,0,1))";
    for (src, part) in [
        (format!("{HORN} {hide} | bake(resolution=128)"), "a"),
        (format!("{HORN} {hide}\ngame_ready(target_tris=90, texture_size=128, lods=[1, 0.6], name=\"t\", collision=\"none\")"), "t_LOD0"),
        (format!("{HORN} {hide}\ngame_ready(target_tris=90, texture_size=128, lods=[1, 0.6], name=\"t\", collision=\"none\")"), "t_LOD1"),
    ] {
        let (n, cut) = islands(&src, part);
        assert!(n <= 3, "{part}: {n} pieces");
        assert!(!cut.is_empty() && cut.iter().all(|x| *x > 0.2), "{part}: cut at {cut:?}");
    }
    let (n, _) = islands(&format!("{HORN} | bake(resolution=128)"), "a");
    assert!(n > 3, "{n}");
    assert!(err("a = box(1,1,1) | hide_seams()").contains("toward="));
}

#[test]
fn skin_between_two_fingers_is_shared_evenly() {
    let s = run("f = sdf_cones([(0,0,0,0.1, 0,4,0,0.1), (3,0,0,0.1, 3,4,0,0.1)]) | sdf_union(sdf_plates([(0,0.2,0), (3,0.2,0), (3,3.8,0), (0,3.8,0)], 0.1)) | to_mesh(voxel=0.05, threshold=0)
  | armature(bones=[(\"a\",(0,0,0),(0,4,0)), (\"b\",(3,0,0),(3,4,0))], weights=\"capsules\", radii=0.1, web=0.1)");
    let m = s.get_part("f").expect("part");
    let (a, b) = (point_weights(m, "a").expect("a"), point_weights(m, "b").expect("b"));
    for (i, p) in m.verts.iter().enumerate() {
        assert!((a[i] + b[i] - 1.0).abs() < 1e-5);
        if (p.x - 1.5).abs() < 0.03 {
            assert!((a[i] - 0.5).abs() < 0.05, "{} at {p:?}", a[i]);
        }
        if (p.x - 0.8).abs() < 0.03 {
            assert!((0.7..0.97).contains(&a[i]), "{} at {p:?}", a[i]);
        }
        if p.x < 0.1 {
            assert!(a[i] > 0.97, "{} at {p:?}", a[i]);
        }
    }
}

#[test]
fn wings_beside_the_head_stay_where_they_are_when_the_mouth_opens() {
    let body = "sdf_cones([(0,0,0,1, 0,-3,0,0.6, 0), (0,0.2,0,0.8, 0,0.4,-3,0.7, 0.3), (0,0.2,-1.5,0.3, 6,-1.5,-1.5,0.25, 0.2)], mirror=\"x\")";
    let mouth = "sdf_mouth(hinge=(0,0.4,0), front=(0,-3.6,0), open=30, corner=1.2, wall=0.2, roof=0.25, floor=0.25, lip=0.05, neck=(1.1, 2.6), side=(1.2, 2.2))";
    let s = run(&format!("a = {body} | {mouth} | to_mesh(voxel=0.12, threshold=0)\nb = {body} | to_mesh(voxel=0.12, threshold=0)"));
    let jaw = marmor_core::attributes::point_weights(solid(&s, "a"), "jaw").expect("the jaw has a group");
    let far = |m: &marmor_core::PolyMesh| m.verts.iter().filter(|v| v.x > 3.0).fold(0.0f64, |f, v| f.fmax(-v.y));
    assert!(solid(&s, "a").verts.iter().zip(&jaw).all(|(v, w)| v.x.abs() < 2.4 || *w < 1e-6) && jaw.iter().any(|w| *w > 0.9));
    assert!((far(solid(&s, "a")) - far(solid(&s, "b"))).abs() < 0.02);
    assert!(err(&format!("a = {body} | {} | to_mesh()", mouth.replace("side=(1.2, 2.2)", "side=(2, 1)"))).contains("side must be"));
}

#[test]
fn legs_under_the_head_stay_where_they_are_when_the_mouth_opens() {
    let body = "sdf_cones([(0,0,0,1, 0,-3,0,0.6, 0), (0,0.2,0,0.8, 0,0.4,-3,0.7, 0.3), (0,0.4,-3,0.3, 0,0.4,-6,0.25, 0.2)])";
    let mouth = "sdf_mouth(hinge=(0,0.4,0), front=(0,-3.6,0), open=30, corner=1.2, wall=0.2, roof=0.25, floor=0.25, lip=0.05, neck=(1.1, 2.6))";
    let s = run(&format!("a = {body} | {mouth} | to_mesh(voxel=0.12, threshold=0)\nb = {body} | to_mesh(voxel=0.12, threshold=0)"));
    let foot = |m: &marmor_core::PolyMesh| m.verts.iter().filter(|v| v.z < -4.0).fold((0.0f64, 0.0f64), |f, v| (f.0.fmax((v.y - 0.4).abs()), f.1.fmax(v.x.abs())));
    let (a, b) = (foot(solid(&s, "a")), foot(solid(&s, "b")));
    assert!((a.0 - b.0).abs() < 0.02 && (a.1 - b.1).abs() < 0.02, "{a:?} {b:?}");
    assert_eq!(MeshInvariants::compute(solid(&s, "a")).components, 1);
    assert!(err(&format!("a = {body} | {} | to_mesh()", mouth.replace("neck=(1.1, 2.6)", "neck=(2, 1)"))).contains("neck must be"));
}

#[test]
fn weights_can_be_read_from_a_distance_field() {
    let s = run("body = sdf_cones([(0,0,0,1, 0,0,0,1)])\nOUT = \"at(body)\"\na = box(4,1,1) | subdivide(3) | vgroup(\"wing\", expr=\"d = OUT; smoothstep(0, 0.5, d)\") | vgroup(\"root\", expr=\"1 - smoothstep(0, 0.5, at(body))\") | attr(\"far\", expr=\"hypot(x, y, z)\") | vgroup(\"side\", expr=\"0.5*OUT*(x > 1.5)\")");
    let m = s.get_part("a").expect("part");
    let (wing, root) = (point_weights(m, "wing").expect("wing"), point_weights(m, "root").expect("root"));
    assert!(m.verts.iter().zip(&wing).all(|(v, w)| if v.len() < 1.0 { *w < 1e-9 } else if v.len() > 1.5 { *w > 0.999 } else { true }));
    assert!(wing.iter().zip(&root).all(|(a, b)| (a + b - 1.0).abs() < 1e-6) && wing.iter().any(|w| *w > 0.999));
    let side = point_weights(m, "side").expect("side");
    assert!(m.verts.iter().zip(&side).all(|(v, w)| (*w > 0.0) == (v.x > 1.5)));
    assert!(err("a = box(1) | vgroup(\"g\", expr=\"q = nothing; q\")").contains("nothing"));
}

#[test]
fn sdf_hulls_are_bodies_with_flat_faces() {
    let s = run("a = sdf_hulls([[(0,0,0), (2,0,0), (0,2,0), (2,2,0), (1,1,3)], [(4,0,0), (5,0,0), (4,1,0), (4.3,0.3,2)]], round=0.05) | to_mesh(voxel=0.2, detail=0.05)");
    let m = s.get_part("a").expect("part");
    let (x, z) = m.verts.iter().fold((f64::MIN, f64::MIN), |(x, z), v| (x.fmax(v.x), z.fmax(v.z)));
    assert!((x - 5.0).abs() < 0.12 && (z - 3.0).abs() < 0.25, "{x} {z}");
    assert!(err("a = sdf_hulls([(0,0,0), (1,0,0), (0,1,0)]) | to_mesh()").contains("four"));
    assert!(err("a = sdf_hulls([(0,0,0), (1,0,0), (0,1,0), (0,0,1)], round=2) | to_mesh()").contains("round"));
}
