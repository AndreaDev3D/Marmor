//! How a boolean leaves a flat face that the cut turned into a face with holes. A polygon cannot
//! hold a hole, so the face is split by cuts from corner to corner (`face_restore`). The cuts are
//! chosen from distances only: cuts of equal length are taken or left together. A symmetric part
//! therefore gets a symmetric layout, and the layout does not depend on the order, numbering,
//! rotation or mirroring of the input. Triangles, volume and surface do not change; only the
//! polygon boundaries inside the flat face move.
//!
//! For reference, not asserted (Marmor does not match Blender's layout and does not claim to):
//! Blender 5.1, Boolean modifier, Exact solver, DIFFERENCE, on the same operands (OBJ), top faces:
//!   slot pocket  box(40,30,20) - box(30,4,6) at the top    quad at +x + C-shaped 8-gon (2 faces)
//!   cyl pocket   - cyl(3,10)                                9-gon + 31-gon (2 faces)
//!   through cyl  - cyl(3,30)                                20-gon + 20-gon (2 faces)
//!   two pockets  - box(4,4,6) at x = -8 and x = 8           quad + quad + 12-gon (symmetric)
//! Marmor before this change: quad at -x + 8-gon (the end chosen by vertex order: the block turned
//! 180 degrees first gave two 6-gons, turned 90 degrees a quad on the long side), 20 + 20,
//! 13 + 27, quad + 12-gon + quad between the pockets.

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::mesh::PolyMesh;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};
use std::collections::{BTreeMap, BTreeSet};

fn part(src: &str) -> PolyMesh {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}: {e}"));
    assert!(obs.ok, "{src}: {}", obs.text);
    let name = s.last_part_name().expect("a part").to_string();
    (**s.get_part(&name).expect("part")).clone()
}

/// Positions rounded to a 1e-6 grid (the variants are compared after turning them back).
type P = (i64, i64, i64);

fn key(m: &PolyMesh, v: usize) -> P {
    let p = m.verts[v];
    let r = |x: f64| (x * 1e6).round() as i64;
    (r(p.x), r(p.y), r(p.z))
}

/// Faces lying in the plane z = `z`.
fn faces_at(m: &PolyMesh, z: f64) -> Vec<usize> {
    (0..m.faces.len()).filter(|&f| m.faces[f].verts.iter().all(|&v| (m.verts[v].z - z).abs() < 1e-9)).collect()
}

/// The layout of the faces at z: each polygon as its corner positions, turned to start at the
/// smallest (winding kept), as a sorted set.
fn layout(m: &PolyMesh, z: f64) -> BTreeSet<Vec<P>> {
    faces_at(m, z)
        .into_iter()
        .map(|f| {
            let l: Vec<P> = m.faces[f].verts.iter().map(|&v| key(m, v)).collect();
            let k = (0..l.len()).min_by_key(|&i| l[i]).unwrap_or(0);
            (0..l.len()).map(|i| l[(k + i) % l.len()]).collect()
        })
        .collect()
}

fn surface(m: &PolyMesh) -> f64 {
    (0..m.faces.len()).map(|f| m.face_area(f)).sum()
}

/// One case: the script (`{A}` = the part's base solid, `{T}` = transform applied to the base and
/// the tools, `{B}` = the transform back), holes in the top face, expected top faces.
struct Case {
    name: &'static str,
    base: &'static str,
    tools: &'static [&'static str],
    holes: usize,
    top_faces: usize,
}

const CASES: &[Case] = &[
    // A rectangular pocket in a rectangle: four corner cuts, a frame of four quads.
    Case { name: "slot pocket", base: "box(40,30,20,z0=0)", tools: &["box(30,4,6,at=(0,0,20))"], holes: 1, top_faces: 4 },
    Case { name: "cyl pocket", base: "box(40,30,20,z0=0)", tools: &["cyl(3,10,at=(0,0,20))"], holes: 1, top_faces: 4 },
    Case { name: "through cyl", base: "box(40,30,20,z0=0)", tools: &["cyl(3,30,at=(0,0,10))"], holes: 1, top_faces: 4 },
    Case {
        name: "two pockets",
        base: "box(40,30,20,z0=0)",
        tools: &["box(4,4,6,at=(-8,0,20))", "box(4,4,6,at=(8,0,20))"],
        holes: 2,
        top_faces: 3,
    },
    // Two round holes in a disc: each hole hangs from the rim by two cuts from two different rim
    // corners (two cuts from one rim corner would leave the big face passing that corner twice).
    Case {
        name: "two holes in a disc",
        base: "cyl(10,20,at=(0,0,10))",
        tools: &["cyl(1,30,at=(-6,0,10))", "cyl(1,30,at=(6,0,10))"],
        holes: 2,
        top_faces: 3,
    },
    // n-fold: a hexagonal hole in a concentric hexagon: six corner cuts, six trapezoids.
    Case { name: "hexagon in hexagon", base: "cyl(10,20,6,at=(0,0,10))", tools: &["cyl(4,10,6,at=(0,0,20))"], holes: 1, top_faces: 6 },
    // A 3 x 3 grid of equal square holes.
    Case {
        name: "grid of holes",
        base: "box(40,40,20,z0=0)",
        tools: &[
            "box(4,4,30,at=(-10,-10,10))", "box(4,4,30,at=(0,-10,10))", "box(4,4,30,at=(10,-10,10))",
            "box(4,4,30,at=(-10,0,10))", "box(4,4,30,at=(0,0,10))", "box(4,4,30,at=(10,0,10))",
            "box(4,4,30,at=(-10,10,10))", "box(4,4,30,at=(0,10,10))", "box(4,4,30,at=(10,10,10))",
        ],
        holes: 9,
        top_faces: 0, // measured below (printed); symmetric by the variant checks
    },
];

/// One cut by the union of the tools. (Cuts made one after another keep the edges of the earlier
/// cuts, as Blender's do: each boolean splits only the faces it touches, so the layout of several
/// cuts in a row follows their order.)
fn script(base: &str, tools: &[&str], fwd: &str, back: &str) -> String {
    let mut tool = tools[0].to_string();
    for t in &tools[1..] {
        tool.push_str(&format!(" | add({t})"));
    }
    format!("p = {base}{fwd} | cut({tool}{fwd}){back}\n")
}

#[test]
fn cut_faces_split_symmetrically_whatever_the_input_order() {
    // (forward transform applied to the base and every tool, transform back on the result)
    let variants: &[(&str, &str, &str)] = &[
        ("as given", "", ""),
        ("turned 90", " | rotate(0,0,90)", " | rotate(0,0,-90)"),
        ("turned 180", " | rotate(0,0,180)", " | rotate(0,0,180)"),
        ("mirrored x", " | mirror(x)", " | mirror(x)"),
        ("mirrored y", " | mirror(y)", " | mirror(y)"),
    ];
    for c in CASES {
        let m0 = part(&script(c.base, c.tools, "", ""));
        let top = m0.aabb().max.z;
        let l0 = layout(&m0, top);
        let (v0, s0) = (m0.signed_volume(), surface(&m0));
        // Triangles of the flat top region: n corners + 2 per hole - 2, however it is split.
        let fs = faces_at(&m0, top);
        let corners: BTreeSet<P> = fs.iter().flat_map(|&f| m0.faces[f].verts.iter().map(|&v| key(&m0, v))).collect();
        let tris: usize = fs.iter().map(|&f| m0.faces[f].verts.len() - 2).sum();
        assert_eq!(tris, corners.len() + 2 * c.holes - 2, "{}: triangles of the top", c.name);
        for &f in &fs {
            let vs = &m0.faces[f].verts;
            let distinct: BTreeSet<usize> = vs.iter().copied().collect();
            assert_eq!(distinct.len(), vs.len(), "{}: top face {f} is not simple", c.name);
        }
        if c.top_faces > 0 {
            assert_eq!(fs.len(), c.top_faces, "{}: top faces {:?}", c.name, fs.iter().map(|&f| m0.faces[f].verts.len()).collect::<Vec<_>>());
        } else {
            eprintln!("{}: {} top faces, sizes {:?}", c.name, fs.len(), fs.iter().map(|&f| m0.faces[f].verts.len()).collect::<Vec<_>>());
        }
        // Tags, material and UVs per source face are as on any face of that source: every top face
        // carries the same tags and material, and a corner's UV depends on its position only.
        let t0 = (&m0.faces[fs[0]].tags, m0.faces[fs[0]].mat_id);
        let mut uv_at: BTreeMap<P, [u64; 2]> = BTreeMap::new();
        for &f in &fs {
            let face = &m0.faces[f];
            assert_eq!((&face.tags, face.mat_id), t0, "{}: top face {f} tags/material", c.name);
            assert_eq!(face.uvs.len(), face.verts.len(), "{}: top face {f} lost its UVs", c.name);
            for (&v, uv) in face.verts.iter().zip(&face.uvs) {
                let bits = [u64::from(uv[0].to_bits()), u64::from(uv[1].to_bits())];
                let prev = *uv_at.entry(key(&m0, v)).or_insert(bits);
                assert_eq!(prev, bits, "{}: UV at a top corner differs between faces", c.name);
            }
        }
        for (vn, fwd, back) in &variants[1..] {
            let m = part(&script(c.base, c.tools, fwd, back));
            assert_eq!(layout(&m, top), l0, "{}: layout {vn} differs", c.name);
            assert!((m.signed_volume() - v0).abs() <= 1e-9 * v0.abs(), "{}: volume {vn}", c.name);
            assert!((surface(&m) - s0).abs() <= 1e-9 * s0, "{}: surface {vn}", c.name);
        }
        // The tools joined in the other order (another vertex numbering of the same tool).
        if c.tools.len() > 1 {
            let rev: Vec<&str> = c.tools.iter().rev().copied().collect();
            let m = part(&script(c.base, &rev, "", ""));
            assert_eq!(layout(&m, top), l0, "{}: layout with the tools joined in reverse differs", c.name);
        }
    }
}

/// The planes of a mesh's faces (unit normal by Newell's method, offset by the mean).
fn face_planes(m: &PolyMesh) -> Vec<([f64; 3], f64)> {
    (0..m.faces.len())
        .map(|f| {
            let vs = &m.faces[f].verts;
            let mut n = [0.0f64; 3];
            for k in 0..vs.len() {
                let (a, b) = (m.verts[vs[k]], m.verts[vs[(k + 1) % vs.len()]]);
                n[0] += (a.y - b.y) * (a.z + b.z);
                n[1] += (a.z - b.z) * (a.x + b.x);
                n[2] += (a.x - b.x) * (a.y + b.y);
            }
            let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            let n = [n[0] / l, n[1] / l, n[2] / l];
            let d = vs.iter().map(|&v| n[0] * m.verts[v].x + n[1] * m.verts[v].y + n[2] * m.verts[v].z).sum::<f64>() / vs.len() as f64;
            (n, d)
        })
        .collect()
}

/// A fixed shuffle of `0..n` (Fisher-Yates on a small LCG), so the test needs no random crate.
fn shuffled(n: usize, seed: u64) -> Vec<usize> {
    let mut v: Vec<usize> = (0..n).collect();
    let mut s = seed;
    for i in (1..n).rev() {
        s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        v.swap(i, ((s >> 33) as usize) % (i + 1));
    }
    v
}

/// (name, base, tool radius, hole positions, one cut per hole)
type HoleCase = (&'static str, &'static str, f64, Vec<(f64, f64)>, bool);

/// Hole patterns (`cut(tool, at=[...])`, and single cuts one after another) leave no stray point:
/// every point of the result lies on the source planes of the faces it bounds (within 1e-9 of the
/// part), every hole wall is one quad, and the list as given, reversed or shuffled gives the same
/// points. Before the snap in `assemble_clean_mesh`, crossings computed next to a rim corner came
/// out up to 1e-5 of the part off the tool's wall (the wall split into triangles, an extra point
/// on the rim), and the seam repair could merge a rim corner into a crossing beside it.
#[test]
fn hole_patterns_leave_every_point_on_its_source_planes() {
    let ring = |n: usize, r: f64| -> Vec<(f64, f64)> {
        (0..n).map(|i| {
            let a = std::f64::consts::TAU * i as f64 / n as f64;
            (r * a.fcos(), r * a.fsin())
        })
        .collect()
    };
    let grid = |k: usize| -> Vec<(f64, f64)> {
        let o = (k as f64 - 1.0) / 2.0;
        (0..k * k).map(|i| (((i / k) as f64 - o) * 5.0, ((i % k) as f64 - o) * 5.0)).collect()
    };
    let r16 = ring(16, 7.0);
    let cases: Vec<HoleCase> = vec![
        ("ring of 6", "cyl(10,2)", 1.0, ring(6, 6.0), false),
        ("ring of 8", "cyl(10,2)", 0.6, ring(8, 7.0), false),
        ("ring of 16", "cyl(10,2)", 0.6, r16.clone(), false),
        ("ring of 32", "cyl(10,2)", 0.4, ring(32, 8.0), false),
        ("3 x 3 grid", "box(20,20,2)", 1.0, grid(3), false),
        ("4 x 4 grid", "box(20,20,2)", 1.0, grid(4), false),
        // Three single cuts (holes 7, 5, 1 of the ring of 16): three stray rim points before.
        ("three cuts in a row", "cyl(10,2)", 0.6, vec![r16[7], r16[5], r16[1]], true),
    ];
    let at = |p: &[(f64, f64)]| p.iter().map(|(x, y)| format!("({x:?}, {y:?}, 0)")).collect::<Vec<_>>().join(", ");
    for (name, base, rad, pts, single) in &cases {
        let base_planes = face_planes(&part(&format!("p = {base}\n")));
        let tool_planes = face_planes(&part(&format!("t = cyl({rad},4)\n")));
        let mut counts = Vec::new();
        let n = pts.len();
        let orders: [(&str, Vec<usize>); 3] = [("as given", (0..n).collect()), ("reversed", (0..n).rev().collect()), ("shuffled", shuffled(n, 7))];
        for (order, idx) in &orders {
            let p: Vec<(f64, f64)> = idx.iter().map(|&i| pts[i]).collect();
            let src = if *single {
                format!("p = {base}{}\n", p.iter().map(|q| format!(" | cut(cyl({rad},4), at=[{}])", at(&[*q]))).collect::<String>())
            } else {
                format!("p = {base} | cut(cyl({rad},4), at=[{}])\n", at(&p))
            };
            let m = part(&src);
            let size = {
                let s = m.aabb().size();
                s.x.fmax(s.y).fmax(s.z)
            };
            let mut planes = base_planes.clone();
            for &(x, y) in &p {
                planes.extend(tool_planes.iter().map(|&(nn, d)| (nn, d + nn[0] * x + nn[1] * y)));
            }
            let (mut worst, mut walls, mut not_quads) = (0.0f64, 0usize, 0usize);
            for f in 0..m.faces.len() {
                let vs = &m.faces[f].verts;
                let dev = planes
                    .iter()
                    .map(|&(nn, d)| vs.iter().map(|&v| (nn[0] * m.verts[v].x + nn[1] * m.verts[v].y + nn[2] * m.verts[v].z - d).abs()).fold(0.0, f64::fmax))
                    .fold(f64::MAX, f64::fmin);
                worst = worst.fmax(dev);
                let zs = vs.iter().map(|&v| m.verts[v].z);
                let span = zs.clone().fold(f64::MIN, f64::fmax) - zs.fold(f64::MAX, f64::fmin);
                let on_hole = p.iter().any(|&(x, y)| vs.iter().all(|&v| (m.verts[v].x - x).fhypot(m.verts[v].y - y) <= rad * 1.001));
                if span > 1e-6 && on_hole {
                    walls += 1;
                    if vs.len() != 4 {
                        not_quads += 1;
                    }
                }
            }
            assert!(worst <= 1e-9 * size, "{name} {order}: a point lies {:.1e} (of the part) off its face's source plane", worst / size);
            assert_eq!(not_quads, 0, "{name} {order}: {not_quads} of {walls} hole wall faces are not quads");
            assert_eq!(MeshInvariants::compute(&m).degenerate_faces, 0, "{name} {order}: zero-area faces");
            counts.push((m.verts.len(), walls));
        }
        assert!(counts.iter().all(|c| *c == counts[0]), "{name}: points / wall faces differ by order: {counts:?}");
    }
}

/// (name, base, tool, hole positions, mirror lines)
type PatternCase = (&'static str, &'static str, &'static str, Vec<(f64, f64)>, Vec<f64>);

/// The layout at z mirrored in the line through the origin at angle `phi` (corners mirrored,
/// winding turned back, each polygon turned to start at its smallest corner).
fn layout_mirrored(m: &PolyMesh, z: f64, phi: f64) -> BTreeSet<Vec<P>> {
    let (c, s) = ((2.0 * phi).fcos(), (2.0 * phi).fsin());
    let r = |x: f64| (x * 1e6).round() as i64;
    faces_at(m, z)
        .into_iter()
        .map(|f| {
            let mut l: Vec<P> = m.faces[f]
                .verts
                .iter()
                .map(|&v| {
                    let p = m.verts[v];
                    (r(p.x * c + p.y * s), r(p.x * s - p.y * c), r(p.z))
                })
                .collect();
            l.reverse();
            let k = (0..l.len()).min_by_key(|&i| l[i]).unwrap_or(0);
            (0..l.len()).map(|i| l[(k + i) % l.len()]).collect()
        })
        .collect()
}

/// `cut(tool, at=[...])` with more tools than one pass takes is laid out once, after the last
/// pass: the top face of a hole pattern has every mirror the part has (a ring of n round holes
/// on a 32-sided disc: the n mirror lines that also map the 32-gons onto themselves; a square
/// grid: both axes and both diagonals), and the same layout for the list as given, reversed or
/// shuffled.
#[test]
fn hole_patterns_at_many_positions_are_laid_out_as_one_cut() {
    use std::f64::consts::PI;
    let ring = |n: usize, r: f64| -> Vec<(f64, f64)> {
        (0..n).map(|i| {
            let a = std::f64::consts::TAU * i as f64 / n as f64;
            (r * a.fcos(), r * a.fsin())
        })
        .collect()
    };
    let grid = |k: usize| -> Vec<(f64, f64)> {
        let o = (k as f64 - 1.0) / 2.0;
        (0..k * k).map(|i| (((i / k) as f64 - o) * 5.0, ((i % k) as f64 - o) * 5.0)).collect()
    };
    let ring_axes = |n: usize| -> Vec<f64> { (0..n).filter(|k| (k * 32) % n == 0).map(|k| PI * k as f64 / n as f64).collect() };
    let square_axes = vec![0.0, PI / 4.0, PI / 2.0, 3.0 * PI / 4.0];
    // (name, base, tool, positions, mirror lines)
    let cases: Vec<PatternCase> = vec![
        ("ring of 6", "cyl(10,2)", "cyl(1,4)", ring(6, 6.0), ring_axes(6)),
        ("ring of 8", "cyl(10,2)", "cyl(0.6,4)", ring(8, 7.0), ring_axes(8)),
        ("ring of 16", "cyl(10,2)", "cyl(0.6,4)", ring(16, 7.0), ring_axes(16)),
        ("ring of 32", "cyl(10,2)", "cyl(0.4,4)", ring(32, 8.0), ring_axes(32)),
        ("3 x 3 grid", "box(20,20,2)", "cyl(1,4)", grid(3), square_axes.clone()),
        ("4 x 4 grid", "box(20,20,2)", "cyl(1,4)", grid(4), square_axes),
    ];
    let src = |base: &str, tool: &str, pts: &[(f64, f64)]| {
        let at: Vec<String> = pts.iter().map(|(x, y)| format!("({x:?}, {y:?}, 0)")).collect();
        format!("p = {base} | cut({tool}, at=[{}])\n", at.join(", "))
    };
    for (name, base, tool, pts, axes) in &cases {
        let m0 = part(&src(base, tool, pts));
        for z in [m0.aabb().min.z, m0.aabb().max.z] {
            let l0 = layout(&m0, z);
            for &phi in axes {
                assert_eq!(layout_mirrored(&m0, z, phi), l0, "{name}: face at z={z} not mirrored in the line at {:.2} deg", phi.to_degrees());
            }
            let rev: Vec<(f64, f64)> = pts.iter().rev().copied().collect();
            assert_eq!(layout(&part(&src(base, tool, &rev)), z), l0, "{name}: reversed list, z={z}");
            let sh: Vec<(f64, f64)> = shuffled(pts.len(), 7).into_iter().map(|i| pts[i]).collect();
            assert_eq!(layout(&part(&src(base, tool, &sh)), z), l0, "{name}: shuffled list, z={z}");
        }
    }
}

#[test]
fn a_pocket_cut_leaves_volume_and_surface_of_the_solid() {
    let m = part("p = box(40,30,20,z0=0) | cut(box(30,4,6,at=(0,0,20)))\n");
    let v = 40.0 * 30.0 * 20.0 - 30.0 * 4.0 * 3.0;
    let s = 2.0 * (40.0 * 30.0 + 40.0 * 20.0 + 30.0 * 20.0) + 2.0 * (30.0 * 3.0 + 4.0 * 3.0);
    assert!((m.signed_volume() - v).abs() <= 1e-9 * v, "volume {}", m.signed_volume());
    assert!((surface(&m) - s).abs() <= 1e-9 * s, "surface {}", surface(&m));
    // In millimetres or metres alike (the tie between equal cuts is relative to the face).
    let small = part("p = box(0.04,0.03,0.02,z0=0) | cut(box(0.03,0.004,0.006,at=(0,0,0.02)))\n");
    assert_eq!(faces_at(&small, small.aabb().max.z).len(), faces_at(&m, 20.0).len());
}
