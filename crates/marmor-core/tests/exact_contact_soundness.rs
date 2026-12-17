//! Seeded randomized soundness of booleans on grid-exact contact configurations: boxes, diamond
//! prisms and octahedra on a half-unit grid that touch at vertices, along edges and across faces
//! (and overlap), cut, joined and intersected. Every result handed back must be a closed oriented
//! manifold; volumes must satisfy |A u B| + |A n B| = |A| + |B| and |A - B| + |A n B| = |A|, and
//! for two boxes equal the inclusion-exclusion values. Both the full boolean and the exact kernel
//! alone are checked, and every result is repeated byte-identically.

use marmor_core::fmath::Fmath;
use marmor_core::boolean::{boolean_op, exact_boolean_for_tests, BoolOp};
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::{make_box, make_loft_exact};
use std::collections::{HashMap, HashSet};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn int(&mut self, lo: i64, hi: i64) -> i64 {
        lo + (self.next() % (hi - lo + 1) as u64) as i64
    }
}

#[derive(Clone, Copy, Debug)]
enum Shape {
    /// min and max corners, in half units
    Box([i64; 3], [i64; 3]),
    /// centre (half units), half-diagonal (half units), axis, half length (half units)
    Diamond([i64; 3], i64, usize, i64),
    /// centre (half units), radius (half units)
    Octa([i64; 3], i64),
}

fn h(v: i64) -> f64 {
    0.5 * v as f64
}

fn mesh(s: Shape) -> PolyMesh {
    match s {
        Shape::Box(lo, hi) => {
            let mut m = make_box(h(hi[0] - lo[0]), h(hi[1] - lo[1]), h(hi[2] - lo[2]), 0);
            m.translate(Vec3::new(h(lo[0] + hi[0]) * 0.5, h(lo[1] + hi[1]) * 0.5, h(lo[2] + hi[2]) * 0.5));
            m
        }
        Shape::Diamond(c, r, axis, l) => {
            let r = h(r);
            let ring = vec![(r, 0.0), (0.0, r), (-r, 0.0), (0.0, -r)];
            let mut m = make_loft_exact(&[(-h(l), ring.clone()), (h(l), ring)], 0).expect("prism");
            // The loft runs along z; turn it onto the axis by permuting coordinates (a rotation).
            for v in &mut m.verts {
                *v = match axis {
                    0 => Vec3::new(v.z, v.x, v.y),
                    1 => Vec3::new(v.y, v.z, v.x),
                    _ => *v,
                };
            }
            m.translate(Vec3::new(h(c[0]), h(c[1]), h(c[2])));
            m
        }
        Shape::Octa(c, r) => {
            let (c, r) = (Vec3::new(h(c[0]), h(c[1]), h(c[2])), h(r));
            let mut m = PolyMesh::new();
            for q in [Vec3::new(r, 0.0, 0.0), Vec3::new(0.0, r, 0.0), Vec3::new(-r, 0.0, 0.0), Vec3::new(0.0, -r, 0.0), Vec3::new(0.0, 0.0, r), Vec3::new(0.0, 0.0, -r)] {
                m.add_vert(c + q);
            }
            for k in 0..4 {
                let (i, j) = (k, (k + 1) % 4);
                m.add_face(vec![i, j, 4], 0, None);
                m.add_face(vec![j, i, 5], 0, None);
            }
            m
        }
    }
}

fn random_shape(rng: &mut Rng, kind: u64) -> Shape {
    match kind {
        0 => {
            let lo = [rng.int(0, 6), rng.int(0, 6), rng.int(0, 6)];
            let hi = [lo[0] + rng.int(1, 4), lo[1] + rng.int(1, 4), lo[2] + rng.int(1, 4)];
            Shape::Box(lo, hi)
        }
        1 => Shape::Diamond([rng.int(1, 9), rng.int(1, 9), rng.int(1, 9)], rng.int(1, 3), rng.int(0, 2) as usize, rng.int(1, 4)),
        _ => Shape::Octa([rng.int(1, 9), rng.int(1, 9), rng.int(1, 9)], rng.int(1, 3)),
    }
}

/// Distance from `p` to triangle `abc` (closest point by regions, Ericson 5.1.5).
fn dist_tri(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> f64 {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return (p - a).len();
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return (p - b).len();
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return (p - (a + ab * (d1 / (d1 - d3)))).len();
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return (p - c).len();
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return (p - (a + ac * (d2 / (d2 - d6)))).len();
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        return (p - (b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6))))).len();
    }
    let den = 1.0 / (va + vb + vc);
    (p - (a + ab * (vb * den) + ac * (vc * den))).len()
}

fn on_surface(m: &PolyMesh, p: Vec3) -> bool {
    m.faces.iter().any(|f| (1..f.verts.len() - 1).any(|k| dist_tri(p, m.verts[f.verts[0]], m.verts[f.verts[k]], m.verts[f.verts[k + 1]]) < 1e-9))
}

/// Closed and oriented; a non-manifold edge or pinched vertex is accepted only where both
/// operands' surfaces pass (the true result touches itself there: the caller refuses it by name).
fn is_solid(m: &PolyMesh, a: &PolyMesh, b: &PolyMesh) -> bool {
    let inv = MeshInvariants::compute(m);
    if !inv.consistent_winding || inv.boundary_edges != 0 {
        eprintln!("wind={} B={}", inv.consistent_winding, inv.boundary_edges);
        return false;
    }
    if inv.non_manifold_edges == 0 && inv.non_manifold_verts == 0 {
        return true;
    }
    // Pinched vertices (more than one fan) and edges with other than two faces.
    let mut edge_faces: HashMap<(usize, usize), usize> = HashMap::new();
    let mut vfaces: Vec<Vec<usize>> = vec![Vec::new(); m.verts.len()];
    for (fi, f) in m.faces.iter().enumerate() {
        for k in 0..f.verts.len() {
            let (u, w) = (f.verts[k], f.verts[(k + 1) % f.verts.len()]);
            *edge_faces.entry((u.min(w), u.max(w))).or_default() += 1;
            vfaces[u].push(fi);
        }
    }
    let mut bad: Vec<Vec3> = edge_faces.iter().filter(|(_, &n)| n != 2).map(|(&(u, w), _)| (m.verts[u] + m.verts[w]) * 0.5).collect();
    for (v, fs) in vfaces.iter().enumerate() {
        // Fans: faces around v joined when they share an edge through v.
        let mut parent: Vec<usize> = (0..fs.len()).collect();
        fn root(p: &mut [usize], mut x: usize) -> usize {
            while p[x] != x {
                x = p[x];
            }
            x
        }
        let nbr = |f: usize| -> Vec<usize> {
            let vs = &m.faces[f].verts;
            let k = vs.iter().position(|&x| x == v).unwrap_or(0);
            vec![vs[(k + 1) % vs.len()], vs[(k + vs.len() - 1) % vs.len()]]
        };
        for i in 0..fs.len() {
            for j in i + 1..fs.len() {
                if nbr(fs[i]).iter().any(|x| nbr(fs[j]).contains(x)) {
                    let (ri, rj) = (root(&mut parent, i), root(&mut parent, j));
                    parent[ri] = rj;
                }
            }
        }
        let fans: HashSet<usize> = (0..fs.len()).map(|i| root(&mut parent, i)).collect();
        if fans.len() > 1 {
            bad.push(m.verts[v]);
        }
    }
    let ok = bad.iter().all(|&p| on_surface(a, p) && on_surface(b, p));
    if !ok {
        eprintln!("NM={} NMV={} at {:?}", inv.non_manifold_edges, inv.non_manifold_verts, bad.iter().find(|&&p| !(on_surface(a, p) && on_surface(b, p))));
    }
    ok
}

fn key(m: &PolyMesh) -> String {
    format!("{:?}", (&m.verts, m.faces.iter().map(|f| f.verts.clone()).collect::<Vec<_>>()))
}

fn box_overlap(a: Shape, b: Shape) -> Option<f64> {
    let (Shape::Box(al, ah), Shape::Box(bl, bh)) = (a, b) else { return None };
    let mut v = 1.0;
    for k in 0..3 {
        v *= (h(ah[k].min(bh[k])) - h(al[k].max(bl[k]))).fmax(0.0);
    }
    Some(v)
}

thread_local! {
    static STAGES: std::cell::RefCell<std::collections::BTreeMap<String, usize>> = const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
}

/// Runs one op with both entry points; returns the full boolean's volume when it succeeded.
fn run(a: &PolyMesh, b: &PolyMesh, op: BoolOp, case: &str) -> (Option<f64>, Option<f64>) {
    if std::env::var_os("MARMOR_BOOL_TRACE").is_some() {
        eprintln!("CASE {case} {op:?}");
    }
    let full = match boolean_op(a, b, op, None, 1) {
        Ok(m) => {
            assert!(m.faces.is_empty() || is_solid(&m, a, b), "{case} {op:?}: boolean_op result is not a closed solid");
            let again = boolean_op(a, b, op, None, 1).expect("second run");
            assert_eq!(key(&m), key(&again), "{case} {op:?}: boolean_op not deterministic");
            Some(m.signed_volume())
        }
        Err(_) => None,
    };
    let (ex, stage, why) = exact_boolean_for_tests(a, b, op);
    let label = match stage {
        "" => why.to_string(),
        "moved" => format!("moved ({})", if why.is_empty() { "no contact attempt" } else { why }),
        s => s.to_string(),
    };
    STAGES.with(|c| *c.borrow_mut().entry(label).or_insert(0) += 1);
    let exact = ex.map(|m| {
        assert!(is_solid(&m, a, b), "{case} {op:?}: exact kernel result is not a closed solid");
        let (again, _, _) = exact_boolean_for_tests(a, b, op);
        assert_eq!(Some(key(&m)), again.map(|x| key(&x)), "{case} {op:?}: exact kernel not deterministic");
        m.signed_volume()
    });
    (full, exact)
}

#[test]
fn grid_exact_contacts_are_sound() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut checked = [0usize; 3];
    for case in 0..240 {
        let a = random_shape(&mut rng, 0);
        let b = random_shape(&mut rng, case % 3);
        let (ma, mb) = (mesh(a), mesh(b));
        let (va, vb) = (ma.signed_volume(), mb.signed_volume());
        assert!(va > 0.0 && vb > 0.0, "case {case}: bad input");
        let name = format!("case {case} {a:?} {b:?}");
        let ops = [BoolOp::Union, BoolOp::Difference, BoolOp::Intersect];
        let res: Vec<(Option<f64>, Option<f64>)> = ops.iter().map(|&op| run(&ma, &mb, op, &name)).collect();
        let tol = 1e-9 * (va + vb);
        for pick in [0usize, 1] {
            let get = |i: usize| if pick == 0 { res[i].0 } else { res[i].1 };
            if let (Some(u), Some(i)) = (get(0), get(2)) {
                assert!((u + i - va - vb).abs() < tol, "{name}: union {u} + intersection {i} != {va} + {vb} (entry {pick})");
            }
            if let (Some(d), Some(i)) = (get(1), get(2)) {
                assert!((d + i - va).abs() < tol, "{name}: difference {d} + intersection {i} != {va} (entry {pick})");
            }
        }
        if let Some(ov) = box_overlap(a, b) {
            // Two boxes: the difference always exists; the others whenever they have volume.
            let d = res[1].0.unwrap_or_else(|| panic!("{name}: box difference refused"));
            assert!((d - (va - ov)).abs() < tol, "{name}: difference {d} vs {}", va - ov);
            if ov > 0.0 {
                let u = res[0].0.unwrap_or_else(|| panic!("{name}: box union refused"));
                assert!((u - (va + vb - ov)).abs() < tol, "{name}: union {u} vs {}", va + vb - ov);
                let i = res[2].0.unwrap_or_else(|| panic!("{name}: box intersection refused"));
                assert!((i - ov).abs() < tol, "{name}: intersection {i} vs {ov}");
            }
        }
        checked[(case % 3) as usize] += 1;
    }
    assert_eq!(checked, [80, 80, 80]);
    let stages = STAGES.with(|c| c.borrow().clone());
    eprintln!("exact kernel stages: {stages:?}");
    // The contact attempt must have been exercised, and only an exact result that is not a
    // manifold (a union of solids touching along an edge or at a point, which no closed manifold
    // can represent) may fall back to the moved tool.
    assert!(stages.get("contact").copied().unwrap_or(0) >= 20, "too few exact contacts exercised: {stages:?}");
    let moved: Vec<&String> = stages.keys().filter(|k| k.starts_with("moved") && k.as_str() != "moved (result not a closed oriented manifold)").collect();
    assert!(moved.is_empty(), "a grid-exact contact was cut on a moved tool: {stages:?}");
}
