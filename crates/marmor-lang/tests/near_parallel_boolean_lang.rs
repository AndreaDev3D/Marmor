//! A tool face nearly parallel to a part face (tilted by less than about 0.08 degrees) that
//! crosses it is cut along their crossing line. Before, the fast kernel took every pair of
//! triangles within that angle as coplanar, cut along the tool triangle's edges only, and left the
//! wedge between the two faces whole: a box cut by a box tilted 0.05 degrees lost 0.027 instead
//! of 0.007, at 0.01 degrees nothing was cut, and a grip cut by a handlebar whose end cap sits
//! nearly parallel to the grip's end cap was refused by both kernels. Pairs that really are
//! coplanar (each triangle's corners within 1e-5 of the other's plane, relative to the largest
//! extent of the two operands together; in model units when that extent is between 0.25 and 8)
//! are still taken as such.

use marmor_core::fmath::Fmath;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};

fn part(src: &str) -> marmor_core::mesh::PolyMesh {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}: {e}"));
    assert!(obs.ok, "{src}: {}", obs.text);
    let name = s.last_part_name().expect("a part").to_string();
    (**s.get_part(&name).expect("part")).clone()
}

/// `box(10,10,2)` cut by `box(4,4,1)` turned by `deg` about y and lifted to z = 1.5: the tool's
/// bottom face crosses the top face near x = 0 and takes a wedge of volume 2 t (2 - u0)^2, with
/// t = tan(deg) and u0 = (1 - cos) / (2 sin) where the crossing lies on the tool's bottom face.
/// 0.1 and 0.3 degrees were already right (outside the angle taken as coplanar); they stay here as
/// the control.
#[test]
fn a_nearly_parallel_tool_face_cuts_its_wedge() {
    for deg in [0.01f64, 0.05, 0.1, 0.3] {
        let m = part(&format!("p = box(10,10,2) | cut(box(4,4,1) | rot(0,{deg},0) | move(0,0,1.5))\n"));
        let a = deg.to_radians();
        let u0 = (1.0 - a.fcos()) / (2.0 * a.fsin());
        let want = 200.0 - 2.0 * a.ftan() * (2.0 - u0).powi(2);
        let got = m.signed_volume();
        assert!((got - want).abs() < 1e-7, "{deg} deg: volume {got}, want {want} (wedge {})", 200.0 - want);
    }
}

/// The control: the tool's bottom face exactly on the top face (0 degrees) is coplanar contact,
/// which cuts nothing and leaves the box as it was (8 points, 6 faces).
#[test]
fn a_tool_face_lying_on_the_part_face_cuts_nothing() {
    let m = part("p = box(10,10,2) | cut(box(4,4,1) | rot(0,0,0) | move(0,0,1.5))\n");
    assert!((m.signed_volume() - 200.0).abs() < 1e-9, "volume {}", m.signed_volume());
    assert_eq!((m.verts.len(), m.faces.len()), (8, 6));
}

/// The motocross grip: a tube cut by a slightly curved handlebar tube that ends exactly where the
/// grip ends, so the two end caps are nearly parallel and cross. Both kernels refused it.
#[test]
fn a_grip_cut_by_a_bar_ending_at_its_end_builds() {
    let src = concat!(
        "units(\"mm\")\n",
        "_hb = tube([(-540.942928,-160.049628,1501.24069), (-490.229529,-184.55335,1501.39578), (-416.873449,-220.223325,1501.86104), (-338.554591,-256.823821,1500.77543), (-272.952854,-284.119107,1496.27792), (-227.202233,-298.891129,1485.84833), (-191.066998,-306.761787,1471.15385), (-156.172457,-310.755273,1456.61445), (-114.143921,-313.895782,1446.65012), (-60.3287841,-316.687345,1441.99752), (0,-317.617866,1440.44665), (60.3287841,-316.687345,1441.99752), (114.143921,-313.895782,1446.65012), (156.172457,-310.755273,1456.61445), (191.066998,-306.761787,1471.15385), (227.202233,-298.891129,1485.84833), (272.952854,-284.119107,1496.27792), (338.554591,-256.823821,1500.77543), (416.873449,-220.223325,1501.86104), (490.229529,-184.55335,1501.39578), (540.942928,-160.049628,1501.24069)], r=12.4069479, segs=16)\n",
        "grip_r = tube([(-409.42928,-223.702184,1501.75786), (-540.942928,-160.049628,1501.24069)], r=19.8511166, segs=16) | add(tube([(-409.42928,-223.702184,1501.75786), (-419.354839,-219.01673,1501.8453)], r=24.8138958, segs=16)) | cut(_hb)\n",
    );
    let m = part(src);
    assert!(m.signed_volume() > 0.0);
}
