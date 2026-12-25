//! Watertight, manifold, semantically tagged primitive & procedural generators.
//! All primitives follow Z-up right-handed coordinates with exact outward winding.

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use smallvec::{smallvec, SmallVec};
use std::f64::consts::PI;

/// Axis-aligned box centered at the origin with dimensions (sx, sy, sz).
pub fn make_box(sx: f64, sy: f64, sz: f64, op_id: u32) -> PolyMesh {
    if !sx.is_finite() || !sy.is_finite() || !sz.is_finite() || sx <= 1e-9 || sy <= 1e-9 || sz <= 1e-9 {
        return PolyMesh::new();
    }
    let hx = sx * 0.5;
    let hy = sy * 0.5;
    let hz = sz * 0.5;
    let mut m = PolyMesh::new();
    let v = [
        m.add_vert(Vec3::new(-hx, -hy, -hz)), // 0
        m.add_vert(Vec3::new(hx, -hy, -hz)),  // 1
        m.add_vert(Vec3::new(hx, hy, -hz)),   // 2
        m.add_vert(Vec3::new(-hx, hy, -hz)),  // 3
        m.add_vert(Vec3::new(-hx, -hy, hz)),  // 4
        m.add_vert(Vec3::new(hx, -hy, hz)),   // 5
        m.add_vert(Vec3::new(hx, hy, hz)),    // 6
        m.add_vert(Vec3::new(-hx, hy, hz)),   // 7
    ];
    m.add_face(smallvec![v[4], v[5], v[6], v[7]], op_id, Some("top"));
    m.add_face(smallvec![v[0], v[3], v[2], v[1]], op_id, Some("bottom"));
    m.add_face(smallvec![v[0], v[1], v[5], v[4]], op_id, Some("front"));
    m.add_face(smallvec![v[2], v[3], v[7], v[6]], op_id, Some("back"));
    m.add_face(smallvec![v[3], v[0], v[4], v[7]], op_id, Some("left"));
    m.add_face(smallvec![v[1], v[2], v[6], v[5]], op_id, Some("right"));
    m
}

/// Regular N-sided prism (or cylinder when segs is large) aligned with Z, centered at origin.
/// Vertices start at angle 0 (+X), so a 6-sided prism has X in [-r, r] and Y in [-0.866r, 0.866r].
pub fn make_cylinder(radius: f64, height: f64, segs: usize, op_id: u32) -> PolyMesh {
    make_cone(radius, radius, height, segs, op_id)
}

/// Cone or frustum aligned with Z, centered at origin (z in [-h/2, +h/2]).
pub fn make_cone(r_bot: f64, r_top: f64, height: f64, segs: usize, op_id: u32) -> PolyMesh {
    let segs = segs.clamp(3, 128);
    let hz = height * 0.5;
    let mut m = PolyMesh::new();

    if !height.is_finite()
        || height <= 1e-9
        || !r_bot.is_finite()
        || !r_top.is_finite()
        || r_bot < 0.0
        || r_top < 0.0
        || (r_top <= 1e-9 && r_bot <= 1e-9)
    {
        return m;
    }

    if r_top <= 1e-9 {
        let apex = m.add_vert(Vec3::new(0.0, 0.0, hz));
        let mut bot_ring = Vec::with_capacity(segs);
        for i in 0..segs {
            let a = 2.0 * PI * (i as f64) / (segs as f64);
            bot_ring.push(m.add_vert(Vec3::new(r_bot * a.fcos(), r_bot * a.fsin(), -hz)));
        }
        for i in 0..segs {
            let j = (i + 1) % segs;
            m.add_face(smallvec![bot_ring[i], bot_ring[j], apex], op_id, Some("side"));
        }
        let bot_rev: smallvec::SmallVec<[usize; 4]> = bot_ring.iter().rev().copied().collect();
        m.add_face(bot_rev, op_id, Some("bottom"));
        return m;
    }

    if r_bot <= 1e-9 {
        let apex = m.add_vert(Vec3::new(0.0, 0.0, -hz));
        let mut top_ring = Vec::with_capacity(segs);
        for i in 0..segs {
            let a = 2.0 * PI * (i as f64) / (segs as f64);
            top_ring.push(m.add_vert(Vec3::new(r_top * a.fcos(), r_top * a.fsin(), hz)));
        }
        for i in 0..segs {
            let j = (i + 1) % segs;
            m.add_face(smallvec![apex, top_ring[j], top_ring[i]], op_id, Some("side"));
        }
        let top_f: smallvec::SmallVec<[usize; 4]> = top_ring.iter().copied().collect();
        m.add_face(top_f, op_id, Some("top"));
        return m;
    }

    let mut bot_ring = Vec::with_capacity(segs);
    let mut top_ring = Vec::with_capacity(segs);
    for i in 0..segs {
        let a = 2.0 * PI * (i as f64) / (segs as f64);
        let (s, c) = a.fsin_cos();
        bot_ring.push(m.add_vert(Vec3::new(r_bot * c, r_bot * s, -hz)));
        top_ring.push(m.add_vert(Vec3::new(r_top * c, r_top * s, hz)));
    }
    for i in 0..segs {
        let j = (i + 1) % segs;
        m.add_face(
            smallvec![bot_ring[i], bot_ring[j], top_ring[j], top_ring[i]],
            op_id,
            Some("side"),
        );
    }
    let bot_rev: smallvec::SmallVec<[usize; 4]> = bot_ring.iter().rev().copied().collect();
    m.add_face(bot_rev, op_id, Some("bottom"));
    let top_f: smallvec::SmallVec<[usize; 4]> = top_ring.iter().copied().collect();
    m.add_face(top_f, op_id, Some("top"));
    m
}

/// UV sphere centered at origin.
pub fn make_sphere(radius: f64, u_segs: usize, v_segs: usize, op_id: u32) -> PolyMesh {
    if !radius.is_finite() || radius <= 1e-9 {
        return PolyMesh::new();
    }
    let u_segs = u_segs.clamp(4, 96);
    let v_segs = v_segs.clamp(3, 48);
    let mut m = PolyMesh::new();
    let south = m.add_vert(Vec3::new(0.0, 0.0, -radius));
    let north = m.add_vert(Vec3::new(0.0, 0.0, radius));
    let mut rings = Vec::with_capacity(v_segs - 1);
    for iv in 1..v_segs {
        let phi = -PI * 0.5 + PI * (iv as f64) / (v_segs as f64);
        let (sp, cp) = phi.fsin_cos();
        let mut ring = Vec::with_capacity(u_segs);
        for iu in 0..u_segs {
            let th = 2.0 * PI * (iu as f64) / (u_segs as f64);
            let (st, ct) = th.fsin_cos();
            ring.push(m.add_vert(Vec3::new(radius * cp * ct, radius * cp * st, radius * sp)));
        }
        rings.push(ring);
    }
    // South cap
    for iu in 0..u_segs {
        let j = (iu + 1) % u_segs;
        m.add_face(smallvec![south, rings[0][j], rings[0][iu]], op_id, Some("surface"));
    }
    // Middle quads
    for ir in 0..(rings.len() - 1) {
        for iu in 0..u_segs {
            let j = (iu + 1) % u_segs;
            m.add_face(
                smallvec![rings[ir][iu], rings[ir][j], rings[ir + 1][j], rings[ir + 1][iu]],
                op_id,
                Some("surface"),
            );
        }
    }
    // North cap
    let last = rings.len() - 1;
    for iu in 0..u_segs {
        let j = (iu + 1) % u_segs;
        m.add_face(smallvec![north, rings[last][iu], rings[last][j]], op_id, Some("surface"));
    }
    m
}

/// Most subdivision levels `make_icosphere` accepts (20 * 4^6 = 81,920 triangles).
pub const MAX_ICOSPHERE_SUBDIVS: usize = 7;

/// Icosphere (geodesic sphere) of radius `radius` centred at the origin, numbered like Blender's
/// Ico Sphere: `subdivs = 1` is the icosahedron (20 triangles, a vertex at each pole), and level
/// `n` cuts every icosahedron edge into `k = 2^(n-1)` equal steps, fills each face with the flat
/// triangle grid through those points and pushes every grid point out onto the sphere (Blender
/// subdivides once with `k - 1` cuts and projects afterwards, so its points are these, not
/// repeated midpoints), giving `20 * 4^(subdivs-1)` faces and `10 * 4^(subdivs-1) + 2` vertices.
/// Clamped to `1..=MAX_ICOSPHERE_SUBDIVS`.
pub fn make_icosphere(radius: f64, subdivs: usize, op_id: u32) -> PolyMesh {
    if !radius.is_finite() || radius <= 1e-9 {
        return PolyMesh::new();
    }
    let subdivs = subdivs.clamp(1, MAX_ICOSPHERE_SUBDIVS);
    // Blender's icosahedron (`icovert` in bmo_primitive.cc, radius 200, read north to south: the
    // north pole, the upper ring from +X anticlockwise, the lower ring from 36 degrees, the south
    // pole), so the corners and every grid point built from them sit where Blender's do.
    const ICO: [[f64; 3]; 12] = [
        [0.0, 0.0, 200.0],
        [178.885, 0.0, 89.443],
        [55.277, 170.128, 89.443],
        [-144.72, 105.144, 89.443],
        [-144.72, -105.144, 89.443],
        [55.277, -170.128, 89.443],
        [144.72, 105.144, -89.443],
        [-55.277, 170.128, -89.443],
        [-178.885, 0.0, -89.443],
        [-55.277, -170.128, -89.443],
        [144.72, -105.144, -89.443],
        [0.0, 0.0, -200.0],
    ];
    let mut verts: Vec<Vec3> = ICO.iter().map(|p| Vec3::new(p[0], p[1], p[2]) * (1.0 / 200.0)).collect();
    let mut tris: Vec<[usize; 3]> = Vec::with_capacity(20);
    for k in 0..5 {
        let (u0, u1) = (1 + k, 1 + (k + 1) % 5);
        let (l0, l1) = (6 + k, 6 + (k + 1) % 5);
        tris.push([0, u0, u1]);
        tris.push([u0, l0, u1]);
        tris.push([u1, l0, l1]);
        tris.push([11, l1, l0]);
    }
    // Wind every base triangle outward (normal along its centroid; the solid is convex about 0).
    for t in &mut tris {
        let (a, b, c) = (verts[t[0]], verts[t[1]], verts[t[2]]);
        if (b - a).cross(c - a).dot(a + b + c) < 0.0 {
            t.swap(1, 2);
        }
    }
    let k = 1usize << (subdivs - 1);
    if k > 1 {
        // A grid point is a weighted sum of base corners; key it by its (corner, weight) pairs so
        // points on a shared edge or corner are made once.
        let mut point: std::collections::HashMap<[(usize, usize); 3], usize> = std::collections::HashMap::new();
        let mut fine = Vec::with_capacity(tris.len() * k * k);
        for [a, b, c] in tris {
            let mut at = |u: usize, v: usize, verts: &mut Vec<Vec3>| -> usize {
                if u == k {
                    return b;
                }
                if v == k {
                    return c;
                }
                if u + v == 0 {
                    return a;
                }
                let mut key = [(a, k - u - v), (b, u), (c, v)];
                for w in &mut key {
                    if w.1 == 0 {
                        *w = (usize::MAX, 0);
                    }
                }
                key.sort_unstable();
                *point.entry(key).or_insert_with(|| {
                    let p = (verts[a] * (k - u - v) as f64 + verts[b] * u as f64 + verts[c] * v as f64) * (1.0 / k as f64);
                    verts.push(p.normalized());
                    verts.len() - 1
                })
            };
            for u in 0..k {
                for v in 0..k - u {
                    let (p, q, r) = (at(u, v, &mut verts), at(u + 1, v, &mut verts), at(u, v + 1, &mut verts));
                    fine.push([p, q, r]);
                    if u + v + 1 < k {
                        let s = at(u + 1, v + 1, &mut verts);
                        fine.push([q, s, r]);
                    }
                }
            }
        }
        tris = fine;
        // Blender's sphere pass moves the icosahedron's own corners onto the sphere too (after
        // the grid was laid out between the unmoved ones).
        for v in verts.iter_mut().take(12) {
            *v = v.normalized();
        }
    }
    let mut m = PolyMesh::new();
    for v in verts {
        m.add_vert(v * radius);
    }
    for t in tris {
        m.add_face(smallvec![t[0], t[1], t[2]], op_id, Some("surface"));
    }
    m
}

/// Torus centered at origin lying in the XY plane.
pub fn make_torus(major_r: f64, minor_r: f64, major_segs: usize, minor_segs: usize, op_id: u32) -> PolyMesh {
    if !major_r.is_finite() || !minor_r.is_finite() || major_r <= 1e-9 || minor_r <= 1e-9 {
        return PolyMesh::new();
    }
    let major_segs = major_segs.clamp(6, 96);
    let minor_segs = minor_segs.clamp(4, 48);
    let mut m = PolyMesh::new();
    let mut rings = Vec::with_capacity(major_segs);
    for i in 0..major_segs {
        let u = 2.0 * PI * (i as f64) / (major_segs as f64);
        let (su, cu) = u.fsin_cos();
        let mut ring = Vec::with_capacity(minor_segs);
        for j in 0..minor_segs {
            let v = 2.0 * PI * (j as f64) / (minor_segs as f64);
            let (sv, cv) = v.fsin_cos();
            let r = major_r + minor_r * cv;
            ring.push(m.add_vert(Vec3::new(r * cu, r * su, minor_r * sv)));
        }
        rings.push(ring);
    }
    for i in 0..major_segs {
        let ni = (i + 1) % major_segs;
        for j in 0..minor_segs {
            let nj = (j + 1) % minor_segs;
            m.add_face(
                smallvec![rings[i][j], rings[ni][j], rings[ni][nj], rings[i][nj]],
                op_id,
                Some("surface"),
            );
        }
    }
    m.ensure_outward_winding();
    m
}

/// Revolve a 2D (radius, z) profile around the Z axis to form a watertight solid of revolution.
/// If the first or last point has radius > 0, it is automatically closed to the Z axis at that Z.
pub fn make_revolve(profile: &[(f64, f64)], segs: usize, op_id: u32) -> Result<PolyMesh, String> {
    let (pts, closed_loop) = revolve_profile_points(profile)?;
    let segs = segs.clamp(6, 128);

    let mut m = PolyMesh::new();
    enum Ring {
        Pole(usize),
        Circle(Vec<usize>),
    }
    let mut rings = Vec::with_capacity(pts.len());
    for &(r, z) in &pts {
        if r <= 1e-7 {
            rings.push(Ring::Pole(m.add_vert(Vec3::new(0.0, 0.0, z))));
        } else {
            let mut ring = Vec::with_capacity(segs);
            for j in 0..segs {
                let a = 2.0 * PI * (j as f64) / (segs as f64);
                ring.push(m.add_vert(Vec3::new(r * a.fcos(), r * a.fsin(), z)));
            }
            rings.push(Ring::Circle(ring));
        }
    }

    let n = rings.len();
    let seg_count = if closed_loop { n } else { n - 1 };
    // Blender's Screw UVs (as `screw`): U = step / steps along the turn, V = height; a pole
    // corner sits half-way between its two steps.
    let uv = |j: f64, z: f64| [(j / segs as f64) as f32, z as f32];
    for i in 0..seg_count {
        let ni = (i + 1) % n;
        let (z0, z1) = (pts[i].1, pts[ni].1);
        match (&rings[i], &rings[ni]) {
            (Ring::Pole(_), Ring::Pole(_)) => {}
            (Ring::Pole(p), Ring::Circle(c)) => {
                for j in 0..segs {
                    let nj = (j + 1) % segs;
                    let jf = j as f64;
                    let fi = m.add_face(smallvec![*p, c[nj], c[j]], op_id, Some("cap"));
                    crate::gen_uvs::set(&mut m, fi, vec![uv(jf + 0.5, z0), uv(jf + 1.0, z1), uv(jf, z1)]);
                }
            }
            (Ring::Circle(c), Ring::Pole(p)) => {
                for j in 0..segs {
                    let nj = (j + 1) % segs;
                    let jf = j as f64;
                    let fi = m.add_face(smallvec![c[j], c[nj], *p], op_id, Some("cap"));
                    crate::gen_uvs::set(&mut m, fi, vec![uv(jf, z0), uv(jf + 1.0, z0), uv(jf + 0.5, z1)]);
                }
            }
            (Ring::Circle(c0), Ring::Circle(c1)) => {
                for j in 0..segs {
                    let nj = (j + 1) % segs;
                    let jf = j as f64;
                    let fi = m.add_face(smallvec![c0[j], c0[nj], c1[nj], c1[j]], op_id, Some("profile"));
                    crate::gen_uvs::set(&mut m, fi, vec![uv(jf, z0), uv(jf + 1.0, z0), uv(jf + 1.0, z1), uv(jf, z1)]);
                }
            }
        }
    }
    m.ensure_outward_winding();
    Ok(m)
}

/// Revolve a (radius, z) profile through `angle_deg` about the Z axis, starting in the XZ plane
/// (+X) and turning counter-clockwise seen from +Z (clockwise for a negative angle). A partial turn
/// (`0 < |angle| < 360`) is closed by two flat end faces (tag `end`) holding the profile; a full
/// turn is exactly [`make_revolve`]. `segs` counts segments per full turn, so a partial turn uses
/// `ceil(segs * |angle| / 360)` steps. The profile is closed the same way as in `make_revolve`
/// (auto-closed to the axis unless its first and last points coincide), so it may sit off the
/// axis as a closed loop; the closed profile must be a simple polygon.
pub fn make_revolve_angle(profile: &[(f64, f64)], segs: usize, angle_deg: f64, op_id: u32) -> Result<PolyMesh, String> {
    if !angle_deg.is_finite() || angle_deg == 0.0 || angle_deg.abs() > 360.0 {
        return Err(format!("revolve: angle must be a non-zero number of degrees in -360..=360 (got {angle_deg})"));
    }
    if (angle_deg.abs() - 360.0).abs() < 1e-9 {
        return make_revolve(profile, segs, op_id);
    }
    let (pts, closed_loop) = revolve_profile_points(profile)?;
    let segs = segs.clamp(6, 128);
    let steps = ((segs as f64) * angle_deg.abs() / 360.0).ceil().fmax(1.0) as usize;

    // The end faces hold the closed profile, so it must be a simple polygon with area.
    let n = pts.len();
    if n < 3 {
        return Err("revolve: a partial turn needs a profile that encloses an area (at least 3 distinct points once closed to the axis)".into());
    }
    let span = pts.iter().fold(0.0f64, |acc, p| acc.fmax(p.0.abs()).fmax(p.1.abs())).fmax(1e-12);
    let area2: f64 = (0..n).map(|i| {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        a.0 * b.1 - b.0 * a.1
    }).sum();
    if area2.abs() <= 1e-12 * span * span {
        return Err("revolve: the closed profile has no area, so a partial turn has nothing to cap".into());
    }
    for i in 0..n {
        for j in (i + 1)..n {
            // Skip edges that share a corner.
            if j == i + 1 || (i == 0 && j == n - 1) {
                continue;
            }
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            let (c, d) = (pts[j], pts[(j + 1) % n]);
            if crate::curves::segs_properly_intersect(a, b, c, d) {
                return Err(format!(
                    "revolve: the closed profile crosses itself (edge {i} meets edge {j}), so its end faces would not be simple polygons"
                ));
            }
        }
    }

    let mut m = PolyMesh::new();
    let total = angle_deg.to_radians();
    // Per profile point: one axis vertex, or `steps + 1` vertices along the arc.
    let rings: Vec<Result<usize, Vec<usize>>> = pts
        .iter()
        .map(|&(r, z)| {
            if r <= 1e-7 {
                Ok(m.add_vert(Vec3::new(0.0, 0.0, z)))
            } else {
                Err((0..=steps)
                    .map(|j| {
                        let a = total * (j as f64) / (steps as f64);
                        m.add_vert(Vec3::new(r * a.fcos(), r * a.fsin(), z))
                    })
                    .collect())
            }
        })
        .collect();
    let at = |ring: &Result<usize, Vec<usize>>, j: usize| match ring {
        Ok(p) => *p,
        Err(c) => c[j],
    };
    let seg_count = if closed_loop { n } else { n - 1 };
    // Blender's Screw UVs (as `screw`): U = step x (angle / 360) / steps, V = height; a pole
    // corner sits half-way between its two steps. The end faces take (radius, height).
    let u_scale = angle_deg / 360.0 / steps as f64;
    let uv = |j: f64, z: f64| [(j * u_scale) as f32, z as f32];
    for i in 0..seg_count {
        let ni = (i + 1) % n;
        let (z0, z1) = (pts[i].1, pts[ni].1);
        match (&rings[i], &rings[ni]) {
            (Ok(_), Ok(_)) => {}
            (Ok(p), Err(c)) => {
                for j in 0..steps {
                    let jf = j as f64;
                    let fi = m.add_face(smallvec![*p, c[j + 1], c[j]], op_id, Some("cap"));
                    crate::gen_uvs::set(&mut m, fi, vec![uv(jf + 0.5, z0), uv(jf + 1.0, z1), uv(jf, z1)]);
                }
            }
            (Err(c), Ok(p)) => {
                for j in 0..steps {
                    let jf = j as f64;
                    let fi = m.add_face(smallvec![c[j], c[j + 1], *p], op_id, Some("cap"));
                    crate::gen_uvs::set(&mut m, fi, vec![uv(jf, z0), uv(jf + 1.0, z0), uv(jf + 0.5, z1)]);
                }
            }
            (Err(c0), Err(c1)) => {
                for j in 0..steps {
                    let jf = j as f64;
                    let fi = m.add_face(smallvec![c0[j], c0[j + 1], c1[j + 1], c1[j]], op_id, Some("profile"));
                    crate::gen_uvs::set(&mut m, fi, vec![uv(jf, z0), uv(jf + 1.0, z0), uv(jf + 1.0, z1), uv(jf, z1)]);
                }
            }
        }
    }
    // End faces: the profile at the start angle, and reversed at the end angle, so each shares
    // every edge with the side faces in the opposite direction.
    let start: SmallVec<[usize; 4]> = rings.iter().map(|r| at(r, 0)).collect();
    let end: SmallVec<[usize; 4]> = rings.iter().rev().map(|r| at(r, steps)).collect();
    let flat = |&(r, z): &(f64, f64)| [r as f32, z as f32];
    let fs = m.add_face(start, op_id, Some("end"));
    crate::gen_uvs::set(&mut m, fs, pts.iter().map(flat).collect());
    let fe = m.add_face(end, op_id, Some("end"));
    crate::gen_uvs::set(&mut m, fe, pts.iter().rev().map(flat).collect());
    m.ensure_outward_winding();
    Ok(m)
}

/// Clean a revolve profile (finite, non-negative radii, no consecutive duplicates) and close it:
/// a profile whose first and last points coincide is a closed loop; otherwise open ends are
/// joined to the Z axis. Returns the points (without the repeated closing point) and whether the
/// profile was a closed loop.
fn revolve_profile_points(profile: &[(f64, f64)]) -> Result<(Vec<(f64, f64)>, bool), String> {
    if profile.len() < 2 {
        return Err("revolve profile requires at least 2 (r, z) points".into());
    }
    if let Some((i, &(r, z))) = profile.iter().enumerate().find(|(_, p)| !p.0.is_finite() || !p.1.is_finite()) {
        return Err(format!("revolve: profile point {i} ({r}, {z}) is not finite"));
    }
    if let Some((i, &(r, z))) = profile.iter().enumerate().find(|(_, p)| p.0 < 0.0) {
        return Err(format!(
            "revolve: profile point {i} ({r}, {z}) has a negative radius; radii must be >= 0 (the profile is (r, z) on one side of the axis)"
        ));
    }
    // Clean consecutive duplicates and build explicit list starting/ending at r=0 if needed
    let mut pts: Vec<(f64, f64)> = Vec::new();
    for &(r, z) in profile {
        let r = r.fmax(0.0);
        if let Some(&(pr, pz)) = pts.last() {
            if (pr - r).fhypot(pz - z) < 1e-9 {
                continue;
            }
        }
        pts.push((r, z));
    }
    if pts.len() < 2 {
        return Err("revolve profile collapsed to fewer than 2 distinct points".into());
    }
    let last = *pts.last().expect("revolve profile has at least 2 points");
    let closed_loop = (pts[0].0 - last.0).fhypot(pts[0].1 - last.1) < 1e-7;
    if closed_loop {
        pts.pop();
    } else {
        if pts[0].0 > 1e-7 {
            pts.insert(0, (0.0, pts[0].1));
        }
        if let Some(&(lr, lz)) = pts.last() {
            if lr > 1e-7 {
                pts.push((0.0, lz));
            }
        }
    }

    Ok((pts, closed_loop))
}

/// How an open tube end is closed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TubeCap {
    /// A flat disc exactly at the path end (the classic cut pipe).
    Flat,
    /// A hemisphere centred on the path end: the tube grows by its radius there (capsule end).
    Round,
    /// A flat end whose rim is rounded with this fillet radius; the end face moves out by the
    /// fillet radius. A radius at or above the tube radius is the same as `Round`.
    Fillet(f64),
}

impl TubeCap {
    /// Parse `flat` / `round` (aliases `none`, `cut`, `hemi`, `dome`, `ball`).
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "flat" | "cut" | "none" => Ok(TubeCap::Flat),
            "round" | "hemi" | "dome" | "ball" => Ok(TubeCap::Round),
            other => Err(format!(
                "unknown tube cap '{other}' (use flat, round, or a number for a rounded-rim fillet radius)"
            )),
        }
    }
}

/// Sweep a circular tube along a 3D polyline using twist-free parallel transport frames and miter
/// joints (see `add_sweep_rings`), with flat end caps.
pub fn make_tube(points: &[Vec3], radius: f64, ring_segs: usize, closed: bool, op_id: u32) -> Result<PolyMesh, String> {
    make_tube_capped(points, radius, ring_segs, closed, (TubeCap::Flat, TubeCap::Flat), op_id)
}

/// Close one open tube end: `ring` is the end ring (a circle of `radius` round `center`, normal to
/// `out`, which points away from the tube). `start` selects the winding of the start end.
#[expect(
    clippy::too_many_arguments,
    reason = "internal helper shared by both tube ends"
)]
pub(crate) fn add_tube_cap(
    m: &mut PolyMesh,
    ring: &[usize],
    center: Vec3,
    out: Vec3,
    radius: f64,
    cap: TubeCap,
    start: bool,
    op_id: u32,
) {
    let tag = Some(if start { "cap_start" } else { "cap_end" });
    // Faces between ring `a` (nearer the tube) and ring `b` (further out). The wall convention is
    // [i[j], ni[j], ni[nj], i[nj]] with `ni` further along the path; at the start "further along"
    // is towards the tube, so the two rings swap roles there.
    let quad = |m: &mut PolyMesh, a: &[usize], b: &[usize]| {
        let k = a.len();
        for j in 0..k {
            let nj = (j + 1) % k;
            let (f, uv): (SmallVec<[usize; 4]>, [usize; 4]) = if start {
                (smallvec![b[j], a[j], a[nj], b[nj]], [j, j, nj, nj])
            } else {
                (smallvec![a[j], b[j], b[nj], a[nj]], [j, j, nj, nj])
            };
            // Blender's cap rule (a filled cap's corner takes its ring index, V 0) on every ring.
            let fi = m.add_face(f, op_id, tag);
            crate::gen_uvs::set(m, fi, uv.iter().map(|&q| crate::gen_uvs::cap(q, k)).collect());
        }
    };
    let close = |m: &mut PolyMesh, last: &[usize]| {
        let k = last.len();
        let (f, uv): (SmallVec<[usize; 4]>, Vec<[f32; 2]>) = if start {
            (last.iter().copied().collect(), (0..k).map(|q| crate::gen_uvs::cap(q, k)).collect())
        } else {
            (last.iter().rev().copied().collect(), (0..k).rev().map(|q| crate::gen_uvs::cap(q, k)).collect())
        };
        let fi = m.add_face(f, op_id, tag);
        crate::gen_uvs::set(m, fi, uv);
    };
    let fillet = match cap {
        TubeCap::Flat => {
            close(m, ring);
            return;
        }
        TubeCap::Round => radius,
        TubeCap::Fillet(f) => f.fmin(radius),
    };
    let base: Vec<Vec3> = ring.iter().map(|&v| m.verts[v] - center).collect();
    // One step per ring segment's worth of arc keeps the cap as fine as the tube's cross-section.
    let steps = (ring.len() / 4).clamp(2, 16);
    let apex = fillet >= radius * (1.0 - 1e-9);
    let mut prev: Vec<usize> = ring.to_vec();
    let ring_steps = if apex { steps - 1 } else { steps };
    for s in 1..=ring_steps {
        let t = std::f64::consts::FRAC_PI_2 * (s as f64) / (steps as f64);
        let scale = (radius - fillet + fillet * t.fcos()) / radius;
        let lift = out * (fillet * t.fsin());
        let next: Vec<usize> = base.iter().map(|&o| m.add_vert(center + o * scale + lift)).collect();
        quad(m, &prev, &next);
        prev = next;
    }
    if apex {
        let tip = m.add_vert(center + out * fillet);
        let k = prev.len();
        for j in 0..k {
            let nj = (j + 1) % k;
            let (f, uv): (SmallVec<[usize; 4]>, [usize; 2]) =
                if start { (smallvec![tip, prev[j], prev[nj]], [j, nj]) } else { (smallvec![tip, prev[nj], prev[j]], [nj, j]) };
            let fi = m.add_face(f, op_id, tag);
            crate::gen_uvs::set(m, fi, vec![[0.5, 0.0], crate::gen_uvs::cap(uv[0], k), crate::gen_uvs::cap(uv[1], k)]);
        }
    } else {
        close(m, &prev);
    }
}

/// [`make_tube`] with a chosen cap for the (start, end) of an open path; ignored when `closed`.
pub fn make_tube_capped(
    points: &[Vec3],
    radius: f64,
    ring_segs: usize,
    closed: bool,
    caps: (TubeCap, TubeCap),
    op_id: u32,
) -> Result<PolyMesh, String> {
    for cap in [caps.0, caps.1] {
        if let TubeCap::Fillet(f) = cap {
            if !f.is_finite() || f <= 0.0 {
                return Err(format!("tube: cap fillet radius must be > 0 (got {f})"));
            }
        }
    }
    if !radius.is_finite() || radius <= 1e-9 {
        return Err(format!("tube requires radius > 0 (got {radius})"));
    }
    if points.len() < 2 {
        return Err("tube requires at least 2 path points".into());
    }
    if points.len() > 256 {
        return Err("tube path exceeds maximum of 256 points".into());
    }
    if let Some(bad) = points.iter().position(|p| !p.is_finite()) {
        return Err(format!("tube: path point {bad} is not finite"));
    }
    // Repeated consecutive points carry no direction and would stack two rings on one spot;
    // a path that returns to its first point is a closed loop (no caps), not two overlapping ends.
    let same_tol_sq = (radius * 1e-6).powi(2);
    let mut cleaned: Vec<Vec3> = Vec::with_capacity(points.len());
    for &p in points {
        if cleaned.last().is_none_or(|q| (p - *q).len_sq() > same_tol_sq) {
            cleaned.push(p);
        }
    }
    let mut closed = closed;
    if cleaned.len() >= 3 && (cleaned[0] - cleaned[cleaned.len() - 1]).len_sq() <= same_tol_sq {
        cleaned.pop();
        closed = true;
    }
    if cleaned.len() < 2 || (closed && cleaned.len() < 3) {
        return Err(format!(
            "tube: path has only {} distinct point(s) after removing repeats (need 2, or 3 for a closed loop)",
            cleaned.len()
        ));
    }
    let points: &[Vec3] = &cleaned;
    let ring_segs = ring_segs.clamp(6, 64);
    let n = points.len();
    let circle: Vec<(f64, f64)> = (0..ring_segs)
        .map(|j| {
            let a = 2.0 * PI * (j as f64) / (ring_segs as f64);
            let (s, c) = a.fsin_cos();
            (radius * c, radius * s)
        })
        .collect();
    let mut m = PolyMesh::new();
    let rings = add_sweep_rings(&mut m, points, closed, Vec3::Y, "tube", &|_| circle.clone())?;

    let seg_count = if closed { n } else { n - 1 };
    // Blender's bevelled-curve UVs: U = path point / (points - 1) (a closed path: / points),
    // V = ring point / ring points, the seams taking 1.
    let uv = |i: usize, j: usize| crate::gen_uvs::surf(i, seg_count, j, ring_segs);
    for i in 0..seg_count {
        let ni = (i + 1) % n;
        for j in 0..ring_segs {
            let nj = (j + 1) % ring_segs;
            let fi = m.add_face(
                smallvec![rings[i][j], rings[ni][j], rings[ni][nj], rings[i][nj]],
                op_id,
                Some("tube"),
            );
            crate::gen_uvs::set(&mut m, fi, vec![uv(i, j), uv(i + 1, j), uv(i + 1, j + 1), uv(i, j + 1)]);
        }
    }
    if !closed {
        // Wall faces traverse rings[0] in reverse (nj -> j) and rings[n-1] forward (j -> nj),
        // so the start cap must traverse forward (j -> nj) and the end cap reverse (nj -> j) for
        // consistent manifold winding; add_tube_cap keeps that for every ring it adds.
        let out_start = (points[0] - points[1]).normalized();
        let out_end = (points[n - 1] - points[n - 2]).normalized();
        add_tube_cap(&mut m, &rings[0], points[0], out_start, radius, caps.0, true, op_id);
        add_tube_cap(&mut m, &rings[n - 1], points[n - 1], out_end, radius, caps.1, false, op_id);
    }
    m.ensure_outward_winding();
    if crate::boolean::has_self_intersections(&m) {
        return Err(format!(
            "tube: sweep self-intersects (the path folds back or turns tighter than radius {radius} allows; widen the turn or reduce r)"
        ));
    }
    Ok(m)
}

/// Elliptical arc tube in the XZ plane (ideal for handles, arches, hooks).
#[expect(
    clippy::too_many_arguments,
    reason = "public primitive constructor API"
)]
pub fn make_arc_tube(
    center: Vec3,
    rx: f64,
    rz: f64,
    start_deg: f64,
    end_deg: f64,
    tube_r: f64,
    arc_segs: usize,
    ring_segs: usize,
    op_id: u32,
) -> Result<PolyMesh, String> {
    if !tube_r.is_finite() || tube_r <= 1e-9 {
        return Err(format!("arc_tube requires r > 0 (got {tube_r})"));
    }
    if !rx.is_finite() || !rz.is_finite() || (rx.abs() <= 1e-9 && rz.abs() <= 1e-9) {
        return Err(format!("arc_tube requires non-zero rx or rz (got rx={rx}, rz={rz})"));
    }
    if !(end_deg - start_deg).is_finite() || (end_deg - start_deg).abs() <= 1e-6 {
        return Err("arc_tube requires non-zero angular span".into());
    }
    let arc_segs = arc_segs.clamp(4, 128);
    let mut pts = Vec::with_capacity(arc_segs + 1);
    for i in 0..=arc_segs {
        let t = (start_deg + (end_deg - start_deg) * (i as f64) / (arc_segs as f64)).to_radians();
        pts.push(Vec3::new(center.x + rx * t.fcos(), center.y, center.z + rz * t.fsin()));
    }
    make_tube(&pts, tube_r, ring_segs, false, op_id)
}

/// Extrude a 2D simple polygon along Z from z0 to z1.
pub fn make_extrude_2d(pts_2d: &[(f64, f64)], z0: f64, z1: f64, op_id: u32) -> Result<PolyMesh, String> {
    if pts_2d.len() < 3 {
        return Err("extrude_2d requires at least 3 2D points".into());
    }
    if !z0.is_finite() || !z1.is_finite() || (z1 - z0).abs() <= 1e-9 {
        return Err(format!("extrude_2d requires |z1 - z0| > 0 (got z0={z0}, z1={z1})"));
    }
    // Ensure CCW winding in XY
    let mut area2 = 0.0;
    let n = pts_2d.len();
    for i in 0..n {
        let (x0, y0) = pts_2d[i];
        let (x1, y1) = pts_2d[(i + 1) % n];
        area2 += x0 * y1 - x1 * y0;
    }
    if !area2.is_finite() || area2.abs() <= 1e-12 {
        return Err("extrude_2d requires non-degenerate 2D polygon with positive area".into());
    }
    let pts: Vec<(f64, f64)> = if area2 < 0.0 {
        pts_2d.iter().rev().copied().collect()
    } else {
        pts_2d.to_vec()
    };

    let mut m = PolyMesh::new();
    let mut bot = Vec::with_capacity(n);
    let mut top = Vec::with_capacity(n);
    for &(x, y) in &pts {
        bot.push(m.add_vert(Vec3::new(x, y, z0)));
        top.push(m.add_vert(Vec3::new(x, y, z1)));
    }
    // Blender's extruded-curve UVs: U = outline point / points round Blender's (clockwise)
    // order, V 0 at the low end and 1 at the high end; the caps take Blender's cap rule.
    let (vb, vt) = if z0 <= z1 { (0, 1) } else { (1, 0) };
    for i in 0..n {
        let j = (i + 1) % n;
        let (ai, aj) = crate::gen_uvs::reversed_pair(i, n);
        let fi = m.add_face(smallvec![bot[i], bot[j], top[j], top[i]], op_id, Some("side"));
        let uv = |a: usize, v: usize| crate::gen_uvs::surf(a, n, v, 1);
        crate::gen_uvs::set(&mut m, fi, vec![uv(ai, vb), uv(aj, vb), uv(aj, vt), uv(ai, vt)]);
    }
    let cap_uv = |k: usize| crate::gen_uvs::cap(n - 1 - k, n);
    let bot_rev: smallvec::SmallVec<[usize; 4]> = bot.iter().rev().copied().collect();
    let fb = m.add_face(bot_rev, op_id, Some("bottom"));
    crate::gen_uvs::set(&mut m, fb, (0..n).rev().map(cap_uv).collect());
    let top_f: smallvec::SmallVec<[usize; 4]> = top.iter().copied().collect();
    let ft = m.add_face(top_f, op_id, Some("top"));
    crate::gen_uvs::set(&mut m, ft, (0..n).map(cap_uv).collect());
    m.ensure_outward_winding();
    Ok(m)
}

/// Hollow cylinder / pipe aligned with Z, centered at origin (`z in [-h/2, +h/2]`).
/// Exact genus=1 manifold topology with zero booleans required.
pub fn make_pipe(r_out: f64, r_in: f64, height: f64, segs: usize, op_id: u32) -> Result<PolyMesh, String> {
    if r_out <= 1e-6 || r_in <= 1e-6 || r_in >= r_out - 1e-6 {
        return Err(format!("pipe requires 0 < r_in ({r_in}) < r_out ({r_out})"));
    }
    if height <= 1e-6 {
        return Err("pipe height must be positive".into());
    }
    let segs = segs.clamp(6, 128);
    let hz = height * 0.5;
    let mut m = PolyMesh::new();
    let mut ob = Vec::with_capacity(segs);
    let mut ot = Vec::with_capacity(segs);
    let mut ib = Vec::with_capacity(segs);
    let mut it = Vec::with_capacity(segs);
    for i in 0..segs {
        let a = 2.0 * PI * (i as f64) / (segs as f64);
        let (s, c) = a.fsin_cos();
        ob.push(m.add_vert(Vec3::new(r_out * c, r_out * s, -hz)));
        ot.push(m.add_vert(Vec3::new(r_out * c, r_out * s, hz)));
        ib.push(m.add_vert(Vec3::new(r_in * c, r_in * s, -hz)));
        it.push(m.add_vert(Vec3::new(r_in * c, r_in * s, hz)));
    }
    for i in 0..segs {
        let j = (i + 1) % segs;
        // Outer wall (outward normal)
        m.add_face(smallvec![ob[i], ob[j], ot[j], ot[i]], op_id, Some("side"));
        // Inner bore (inward normal toward Z axis)
        m.add_face(smallvec![ib[j], ib[i], it[i], it[j]], op_id, Some("bore"));
        // Top annulus (+Z normal)
        m.add_face(smallvec![ot[i], ot[j], it[j], it[i]], op_id, Some("top"));
        // Bottom annulus (-Z normal)
        m.add_face(smallvec![ob[j], ob[i], ib[i], ib[j]], op_id, Some("bottom"));
    }
    m.ensure_outward_winding();
    Ok(m)
}

/// Resample a closed 2D CCW polygon uniformly by perimeter arc-length to `n` vertices,
/// phase-aligned so vertex 0 sits closest to angle 0 (+X from centroid) to prevent loft twist.
fn resample_closed_2d(pts_raw: &[(f64, f64)], n: usize) -> Result<Vec<(f64, f64)>, String> {
    if pts_raw.len() < 3 {
        return Err("loft profile requires at least 3 2D points".into());
    }
    for &(x, y) in pts_raw {
        if !x.is_finite() || !y.is_finite() {
            return Err("loft profile contains non-finite coordinates".into());
        }
    }
    // Ensure CCW winding while keeping pts_raw[0] at index 0
    let mut area2 = 0.0;
    let m = pts_raw.len();
    for i in 0..m {
        let (x0, y0) = pts_raw[i];
        let (x1, y1) = pts_raw[(i + 1) % m];
        area2 += x0 * y1 - x1 * y0;
    }
    let pts: Vec<(f64, f64)> = if area2 < 0.0 {
        let mut rev: Vec<(f64, f64)> = pts_raw.iter().rev().copied().collect();
        rev.rotate_right(1);
        rev
    } else {
        pts_raw.to_vec()
    };
    let mut cum = Vec::with_capacity(m + 1);
    let mut total = 0.0f64;
    cum.push(total);
    for i in 0..m {
        let a = pts[i];
        let b = pts[(i + 1) % m];
        total += (b.0 - a.0).fhypot(b.1 - a.1);
        cum.push(total);
    }
    if total < 1e-9 {
        return Err("loft profile has zero perimeter".into());
    }
    let mut sampled = Vec::with_capacity(n);
    let mut seg = 0usize;
    for k in 0..n {
        let target = total * (k as f64) / (n as f64);
        while seg + 1 < m && cum[seg + 1] < target {
            seg += 1;
        }
        let s0 = cum[seg];
        let s1 = cum[seg + 1];
        let t = if s1 - s0 > 1e-12 { (target - s0) / (s1 - s0) } else { 0.0 };
        let a = pts[seg];
        let b = pts[(seg + 1) % m];
        sampled.push((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
    }
    Ok(sampled)
}

/// Cyclically rotate `curr` to minimize centered squared correspondence distance to `prev`.
/// Translation-invariant and twist-free on arbitrary concave, C-shaped, or pleated profiles.
fn align_ring_to_prev(prev: &[(f64, f64)], curr: &mut [(f64, f64)]) {
    let n = prev.len();
    if n == 0 || curr.len() != n {
        return;
    }
    let inv_n = 1.0 / (n as f64);
    let (mut px, mut py) = (0.0, 0.0);
    let (mut cx, mut cy) = (0.0, 0.0);
    for i in 0..n {
        px += prev[i].0;
        py += prev[i].1;
        cx += curr[i].0;
        cy += curr[i].1;
    }
    px *= inv_n;
    py *= inv_n;
    cx *= inv_n;
    cy *= inv_n;

    let mut best_shift = 0usize;
    let mut best_cost = f64::INFINITY;
    for shift in 0..n {
        let mut cost = 0.0;
        for (i, &(prev_x, prev_y)) in prev.iter().enumerate().take(n) {
            let j = (i + shift) % n;
            let dx = (curr[j].0 - cx) - (prev_x - px);
            let dy = (curr[j].1 - cy) - (prev_y - py);
            cost += dx * dx + dy * dy;
            if cost >= best_cost {
                break;
            }
        }
        if cost < best_cost - 1e-12 {
            best_cost = cost;
            best_shift = shift;
        }
    }
    curr.rotate_left(best_shift);
}

/// Exact (ruled) loft: every section keeps its own vertices, so polygon corners stay sharp, and
/// vertex `i` of each section is joined to vertex `i` of the next. All sections need the same vertex
/// count. Use it for faceted bodies (hoods, chamfered prisms, tapered pockets) whose corners must
/// line up; `make_loft` resamples by arc length instead, which rounds corners off. Side quads that are
/// warped (non-planar) are split into two triangles along the shorter diagonal.
pub fn make_loft_exact(sections: &[(f64, Vec<(f64, f64)>)], op_id: u32) -> Result<PolyMesh, String> {
    if sections.len() < 2 {
        return Err("loft requires at least 2 (z, profile) sections".into());
    }
    let n = sections[0].1.len();
    if n < 3 {
        return Err("loft profile requires at least 3 2D points".into());
    }
    let mut ordered = sections.to_vec();
    ordered.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (k, (z, prof)) in ordered.iter().enumerate() {
        if !z.is_finite() || prof.iter().any(|p| !p.0.is_finite() || !p.1.is_finite()) {
            return Err("loft section contains non-finite values".into());
        }
        if prof.len() != n {
            return Err(format!(
                "loft exact=true needs the same number of points in every section ({n} vs {})",
                prof.len()
            ));
        }
        if k > 0 && (z - ordered[k - 1].0).abs() < 1e-12 {
            return Err(format!("loft exact=true: two sections at the same z = {z}"));
        }
    }
    let mut m = PolyMesh::new();
    let mut rings: Vec<Vec<usize>> = Vec::with_capacity(ordered.len());
    for (z, prof) in &ordered {
        // CCW winding, keeping point 0 first so vertex correspondence survives the flip
        let area2: f64 = (0..n)
            .map(|i| {
                let (a, b) = (prof[i], prof[(i + 1) % n]);
                a.0 * b.1 - b.0 * a.1
            })
            .sum();
        if area2.abs() < 1e-18 {
            return Err(format!("loft section at z = {z} has zero area"));
        }
        let mut pts = prof.clone();
        if area2 < 0.0 {
            pts.reverse();
            pts.rotate_right(1);
        }
        rings.push(pts.iter().map(|&(x, y)| m.add_vert(Vec3::new(x, y, *z))).collect());
    }
    // UVs (loft has no Blender twin): U = point / points round the section, V = section /
    // (sections - 1); the caps take Blender's cap rule, as an extruded outline's.
    let ns = rings.len() - 1;
    let uv = |s: usize, i: usize| crate::gen_uvs::surf(i, n, s, ns);
    for s in 0..(rings.len() - 1) {
        for i in 0..n {
            let j = (i + 1) % n;
            let (a, b, c, d) = (rings[s][i], rings[s][j], rings[s + 1][j], rings[s + 1][i]);
            let (ua, ub, uc, ud) = (uv(s, i), uv(s, i + 1), uv(s + 1, i + 1), uv(s + 1, i));
            let (pa, pb, pc, pd) = (m.verts[a], m.verts[b], m.verts[c], m.verts[d]);
            let nrm = (pb - pa).cross(pc - pa);
            let scale = (pc - pa).len().fmax((pd - pb).len()).fmax(1e-12);
            let planar = nrm.len_sq() > 1e-24 && (nrm.normalized().dot(pd - pa)).abs() <= 1e-9 * scale;
            if planar {
                let fi = m.add_face(smallvec![a, b, c, d], op_id, Some("loft"));
                crate::gen_uvs::set(&mut m, fi, vec![ua, ub, uc, ud]);
            } else if (pc - pa).len_sq() <= (pd - pb).len_sq() {
                let f1 = m.add_face(smallvec![a, b, c], op_id, Some("loft"));
                crate::gen_uvs::set(&mut m, f1, vec![ua, ub, uc]);
                let f2 = m.add_face(smallvec![a, c, d], op_id, Some("loft"));
                crate::gen_uvs::set(&mut m, f2, vec![ua, uc, ud]);
            } else {
                let f1 = m.add_face(smallvec![a, b, d], op_id, Some("loft"));
                crate::gen_uvs::set(&mut m, f1, vec![ua, ub, ud]);
                let f2 = m.add_face(smallvec![b, c, d], op_id, Some("loft"));
                crate::gen_uvs::set(&mut m, f2, vec![ub, uc, ud]);
            }
        }
    }
    let bot_rev: SmallVec<[usize; 4]> = rings[0].iter().rev().copied().collect();
    let fb = m.add_face(bot_rev, op_id, Some("bottom"));
    crate::gen_uvs::set(&mut m, fb, (0..n).rev().map(|k| crate::gen_uvs::cap(k, n)).collect());
    let top_f: SmallVec<[usize; 4]> = rings.last().expect("at least two rings").iter().copied().collect();
    let ft = m.add_face(top_f, op_id, Some("top"));
    crate::gen_uvs::set(&mut m, ft, (0..n).map(|k| crate::gen_uvs::cap(k, n)).collect());
    m.ensure_outward_winding();
    Ok(m)
}

/// Watertight loft interpolating arbitrary 2D cross-section polygons across elevations `(z, poly_2d)`.
pub fn make_loft(sections: &[(f64, Vec<(f64, f64)>)], segs: usize, op_id: u32) -> Result<PolyMesh, String> {
    make_loft_ext(sections, segs, 0.0, true, op_id)
}

/// Extended watertight loft supporting concave-safe cyclic ring alignment (`align`) and
/// open-ended thin-walled hollow shells (`thickness > 0`, ideal for draped mantles, skirts,
/// sleeves, collars, and curved architectural drums without booleans).
pub fn make_loft_ext(
    sections: &[(f64, Vec<(f64, f64)>)],
    segs: usize,
    thickness: f64,
    align: bool,
    op_id: u32,
) -> Result<PolyMesh, String> {
    if sections.len() < 2 {
        return Err("loft requires at least 2 (z, profile) sections".into());
    }
    if !thickness.is_finite() || thickness < 0.0 {
        return Err(format!("loft thickness must be finite and >= 0 (got {thickness})"));
    }
    for (z, _) in sections {
        if !z.is_finite() {
            return Err("loft section z elevation must be finite".into());
        }
    }
    let segs = segs.clamp(8, 128);
    let mut ordered = sections.to_vec();
    ordered.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut rings_2d: Vec<(f64, Vec<(f64, f64)>)> = Vec::with_capacity(ordered.len());
    for (z, prof) in &ordered {
        let mut resampled = resample_closed_2d(prof, segs)?;
        if align {
            if let Some((_, prev)) = rings_2d.last() {
                align_ring_to_prev(prev, &mut resampled);
            }
        }
        rings_2d.push((*z, resampled));
    }

    if thickness > 1e-9 {
        let n_rings = rings_2d.len();
        let outer_pts: Vec<Vec<Vec3>> = rings_2d
            .iter()
            .map(|(z, ring)| ring.iter().map(|&(x, y)| Vec3::new(x, y, *z)).collect())
            .collect();

        // Accumulate smooth outward vertex normals from all incident outer quads
        let mut normals = vec![vec![Vec3::ZERO; segs]; n_rings];
        for s in 0..(n_rings - 1) {
            for i in 0..segs {
                let j = (i + 1) % segs;
                let p00 = outer_pts[s][i];
                let p01 = outer_pts[s][j];
                let p11 = outer_pts[s + 1][j];
                let p10 = outer_pts[s + 1][i];
                let n_tri1 = (p01 - p00).cross(p11 - p00);
                let n_tri2 = (p11 - p00).cross(p10 - p00);
                let qn = n_tri1 + n_tri2;
                if qn.len_sq() > 1e-24 {
                    normals[s][i] += qn;
                    normals[s][j] += qn;
                    normals[s + 1][j] += qn;
                    normals[s + 1][i] += qn;
                }
            }
        }

        let mut m = PolyMesh::new();
        let mut outer_idx = Vec::with_capacity(n_rings);
        let mut inner_idx = Vec::with_capacity(n_rings);
        for s in 0..n_rings {
            let (mut cx, mut cy) = (0.0, 0.0);
            for p in &outer_pts[s] {
                cx += p.x;
                cy += p.y;
            }
            cx /= segs as f64;
            cy /= segs as f64;
            let mut o_ring = Vec::with_capacity(segs);
            let mut i_ring = Vec::with_capacity(segs);
            for i in 0..segs {
                let p = outer_pts[s][i];
                let mut n = normals[s][i];
                if n.len_sq() <= 1e-24 {
                    n = Vec3::new(p.x - cx, p.y - cy, 0.0);
                }
                let unit_n = if n.len_sq() > 1e-24 { n.normalized() } else { Vec3::X };
                o_ring.push(m.add_vert(p));
                i_ring.push(m.add_vert(p - unit_n * thickness));
            }
            outer_idx.push(o_ring);
            inner_idx.push(i_ring);
        }

        // UVs as the solid loft's below, the inner wall mirroring the outer one.
        let uv = |s: usize, i: usize| crate::gen_uvs::surf(i, segs, s, n_rings - 1);
        let cap = |i: usize| crate::gen_uvs::cap(i % segs, segs);
        for s in 0..(n_rings - 1) {
            for i in 0..segs {
                let j = (i + 1) % segs;
                let fo = m.add_face(
                    smallvec![outer_idx[s][i], outer_idx[s][j], outer_idx[s + 1][j], outer_idx[s + 1][i]],
                    op_id,
                    Some("loft"),
                );
                crate::gen_uvs::set(&mut m, fo, vec![uv(s, i), uv(s, i + 1), uv(s + 1, i + 1), uv(s + 1, i)]);
                let fi = m.add_face(
                    smallvec![inner_idx[s][i], inner_idx[s + 1][i], inner_idx[s + 1][j], inner_idx[s][j]],
                    op_id,
                    Some("inner"),
                );
                crate::gen_uvs::set(&mut m, fi, vec![uv(s, i), uv(s + 1, i), uv(s + 1, i + 1), uv(s, i + 1)]);
            }
        }
        let last = n_rings - 1;
        for i in 0..segs {
            let j = (i + 1) % segs;
            let fb = m.add_face(
                smallvec![outer_idx[0][i], inner_idx[0][i], inner_idx[0][j], outer_idx[0][j]],
                op_id,
                Some("bottom"),
            );
            crate::gen_uvs::set(&mut m, fb, vec![cap(i), cap(i), cap(j), cap(j)]);
            let ft = m.add_face(
                smallvec![outer_idx[last][i], outer_idx[last][j], inner_idx[last][j], inner_idx[last][i]],
                op_id,
                Some("top"),
            );
            crate::gen_uvs::set(&mut m, ft, vec![cap(i), cap(j), cap(j), cap(i)]);
        }
        m.ensure_outward_winding();
        return Ok(m);
    }

    let mut m = PolyMesh::new();
    let mut rings = Vec::with_capacity(rings_2d.len());
    for (z, resampled) in &rings_2d {
        let mut ring = Vec::with_capacity(segs);
        for &(x, y) in resampled {
            ring.push(m.add_vert(Vec3::new(x, y, *z)));
        }
        rings.push(ring);
    }
    // UVs (loft has no Blender twin): U = point / points round the section (its perimeter
    // fraction, as the sections are resampled evenly), V = section / (sections - 1); the caps
    // take Blender's cap rule, as an extruded outline's.
    let ns = rings.len() - 1;
    let uv = |s: usize, i: usize| crate::gen_uvs::surf(i, segs, s, ns);
    for s in 0..(rings.len() - 1) {
        for i in 0..segs {
            let j = (i + 1) % segs;
            let fi = m.add_face(
                smallvec![rings[s][i], rings[s][j], rings[s + 1][j], rings[s + 1][i]],
                op_id,
                Some("loft"),
            );
            crate::gen_uvs::set(&mut m, fi, vec![uv(s, i), uv(s, i + 1), uv(s + 1, i + 1), uv(s + 1, i)]);
        }
    }
    let bot_rev: smallvec::SmallVec<[usize; 4]> = rings[0].iter().rev().copied().collect();
    let fb = m.add_face(bot_rev, op_id, Some("bottom"));
    crate::gen_uvs::set(&mut m, fb, (0..segs).rev().map(|k| crate::gen_uvs::cap(k, segs)).collect());
    let top_f: smallvec::SmallVec<[usize; 4]> = rings
        .last()
        .expect("loft produces at least two rings")
        .iter()
        .copied()
        .collect();
    let ft = m.add_face(top_f, op_id, Some("top"));
    crate::gen_uvs::set(&mut m, ft, (0..segs).map(|k| crate::gen_uvs::cap(k, segs)).collect());
    m.ensure_outward_winding();
    Ok(m)
}

/// Watertight thickened 3D parametric surface sheet built from a `rows x cols` grid of 3D points.
/// When `wrap_u == false`, emits an open-edged curved cloth/panel/cape/canopy patch (genus 0)
/// sealed cleanly along all four rims. When `wrap_u == true`, wraps seamlessly around the U
/// columns to form a draped 3D mantle/poncho/skirt (genus 1) with arbitrary non-planar rims.
pub fn make_sheet(
    grid: &[Vec<Vec3>],
    thickness: f64,
    wrap_u: bool,
    op_id: u32,
) -> Result<PolyMesh, String> {
    let rows = grid.len();
    if rows < 2 {
        return Err("sheet requires at least 2 rows of 3D points".into());
    }
    let cols = grid[0].len();
    let min_cols = if wrap_u { 3 } else { 2 };
    if cols < min_cols {
        return Err(format!("sheet requires at least {min_cols} columns per row (got {cols})"));
    }
    if rows * cols > 65_536 {
        return Err(format!("sheet grid too large ({rows}x{cols} > 65536 vertices)"));
    }
    for (r, row) in grid.iter().enumerate() {
        if row.len() != cols {
            return Err(format!(
                "sheet row {r} has {} points, expected uniform {cols}",
                row.len()
            ));
        }
        for p in row {
            if !p.x.is_finite() || !p.y.is_finite() || !p.z.is_finite() {
                return Err("sheet grid contains non-finite coordinates".into());
            }
        }
    }
    if !thickness.is_finite() || thickness <= 1e-6 {
        return Err(format!("sheet thickness must be finite and > 0 (got {thickness})"));
    }

    let n_u = if wrap_u { cols } else { cols - 1 };
    let mut normals = vec![vec![Vec3::ZERO; cols]; rows];
    for r in 0..(rows - 1) {
        for c in 0..n_u {
            let cn = (c + 1) % cols;
            let p00 = grid[r][c];
            let p01 = grid[r][cn];
            let p11 = grid[r + 1][cn];
            let p10 = grid[r + 1][c];
            let qn = (p01 - p00).cross(p11 - p00) + (p11 - p00).cross(p10 - p00);
            if qn.len_sq() > 1e-24 {
                normals[r][c] += qn;
                normals[r][cn] += qn;
                normals[r + 1][cn] += qn;
                normals[r + 1][c] += qn;
            }
        }
    }

    let mut any_valid_n = Vec3::Z;
    'find_valid: for row in normals.iter().take(rows) {
        for n in row.iter().take(cols) {
            if n.len_sq() > 1e-24 {
                any_valid_n = n.normalized();
                break 'find_valid;
            }
        }
    }

    let half_t = 0.5 * thickness;
    let mut m = PolyMesh::new();
    let mut front = vec![vec![0usize; cols]; rows];
    let mut back = vec![vec![0usize; cols]; rows];
    for r in 0..rows {
        for c in 0..cols {
            let n = if normals[r][c].len_sq() > 1e-24 {
                normals[r][c].normalized()
            } else {
                let mut fb = Vec3::ZERO;
                for (dr, dc) in [(-1isize, 0isize), (1, 0), (0, -1), (0, 1)] {
                    let nr = r as isize + dr;
                    let nc = c as isize + dc;
                    if nr >= 0 && nr < rows as isize && nc >= 0 && nc < cols as isize {
                        let cand = normals[nr as usize][nc as usize];
                        if cand.len_sq() > 1e-24 {
                            fb += cand.normalized();
                        }
                    }
                }
                if fb.len_sq() > 1e-24 { fb.normalized() } else { any_valid_n }
            };
            let p = grid[r][c];
            front[r][c] = m.add_vert(p + n * half_t);
            back[r][c] = m.add_vert(p - n * half_t);
        }
    }

    for r in 0..(rows - 1) {
        for c in 0..n_u {
            let cn = (c + 1) % cols;
            m.add_face(
                smallvec![front[r][c], front[r][cn], front[r + 1][cn], front[r + 1][c]],
                op_id,
                Some("front"),
            );
            m.add_face(
                smallvec![back[r][c], back[r + 1][c], back[r + 1][cn], back[r][cn]],
                op_id,
                Some("back"),
            );
        }
    }

    let last_r = rows - 1;
    for c in 0..n_u {
        let cn = (c + 1) % cols;
        m.add_face(
            smallvec![front[0][c], back[0][c], back[0][cn], front[0][cn]],
            op_id,
            Some("rim"),
        );
        m.add_face(
            smallvec![front[last_r][c], front[last_r][cn], back[last_r][cn], back[last_r][c]],
            op_id,
            Some("rim"),
        );
    }

    if !wrap_u {
        let last_c = cols - 1;
        for r in 0..(rows - 1) {
            m.add_face(
                smallvec![front[r][0], front[r + 1][0], back[r + 1][0], back[r][0]],
                op_id,
                Some("rim"),
            );
            m.add_face(
                smallvec![front[r][last_c], back[r][last_c], back[r + 1][last_c], front[r + 1][last_c]],
                op_id,
                Some("rim"),
            );
        }
    }

    m.ensure_outward_winding();
    Ok(m)
}

/// Gives a [`make_sheet`] solid UVs that follow its grid: U runs across each row, V from the first
/// row to the last, both 0 to 1 and spaced by mean length, so a picture of a leaf, a petal or a
/// flag bends with the sheet. Both sides show the same picture.
pub fn sheet_uvs(m: &mut PolyMesh, grid: &[Vec<Vec3>], wrap_u: bool) {
    let (rows, cols) = (grid.len(), grid.first().map_or(0, Vec::len));
    let even = |steps: Vec<f64>| {
        let total: f64 = steps.iter().sum();
        let n = steps.len().max(1) as f64;
        let mut at = vec![0.0f32];
        let mut sum = 0.0;
        for (i, s) in steps.iter().enumerate() {
            sum += s;
            at.push(if total > 1e-12 { (sum / total) as f32 } else { ((i + 1) as f64 / n) as f32 });
        }
        at
    };
    let across = if wrap_u { cols } else { cols.saturating_sub(1) };
    let u = even((0..across).map(|c| grid.iter().map(|r| (r[(c + 1) % cols] - r[c]).len()).sum()).collect());
    let v = even((1..rows).map(|r| (0..cols).map(|c| (grid[r][c] - grid[r - 1][c]).len()).sum()).collect());
    for f in &mut m.faces {
        // Vertices were added row by row, front then back.
        let at: Vec<(usize, usize)> = f.verts.iter().map(|&k| (k / 2 / cols, k / 2 % cols)).collect();
        let seam = wrap_u && at.iter().any(|p| p.1 == 0) && at.iter().any(|p| p.1 == cols - 1);
        f.uvs = at.iter().map(|&(r, c)| [u[if seam && c == 0 { cols } else { c }], v[r]]).collect();
    }
}

/// Watertight 3D-printable helical screw thread shaft aligned with Z (z in [0, pitch * turns]).
/// Uses smooth trapezoidal V-thread radial displacement with clean entry/exit runout tapers.
pub fn make_thread(
    r_minor: f64,
    r_major: f64,
    pitch: f64,
    turns: f64,
    segs_per_turn: usize,
    op_id: u32,
) -> Result<PolyMesh, String> {
    if r_minor <= 1e-5 || r_major <= r_minor + 1e-5 {
        return Err("thread requires 0 < r_minor < r_major".into());
    }
    if pitch <= 1e-5 || turns <= 0.25 {
        return Err("thread requires pitch > 0 and turns > 0.25".into());
    }
    let segs = segs_per_turn.clamp(12, 96);
    let height = pitch * turns;
    let rings_per_pitch = 8usize;
    let n_rings = ((turns * rings_per_pitch as f64).ceil() as usize).clamp(8, 128);
    let depth = r_major - r_minor;

    let mut m = PolyMesh::new();
    let mut rings = Vec::with_capacity(n_rings + 1);
    for ir in 0..=n_rings {
        let u = (ir as f64) / (n_rings as f64);
        let z = u * height;
        // Smooth entry/exit thread fade over first & last 0.35 pitch so end caps stay exact circles
        let fade_lo = (z / (0.35 * pitch)).clamp(0.0, 1.0);
        let fade_hi = ((height - z) / (0.35 * pitch)).clamp(0.0, 1.0);
        let fade = fade_lo.fmin(fade_hi);

        let mut ring = Vec::with_capacity(segs);
        for j in 0..segs {
            let frac = (j as f64) / (segs as f64);
            let a = 2.0 * PI * frac;
            let phase = ((z / pitch) - frac).rem_euclid(1.0);
            // Crisp ISO-style trapezoidal thread profile: root flat -> flank -> crest flat -> flank
            let wave = if phase < 0.12 {
                0.0
            } else if phase < 0.44 {
                (phase - 0.12) / 0.32
            } else if phase < 0.56 {
                1.0
            } else if phase < 0.88 {
                1.0 - (phase - 0.56) / 0.32
            } else {
                0.0
            };
            let r = r_minor + depth * wave * fade;
            let (s, c) = a.fsin_cos();
            ring.push(m.add_vert(Vec3::new(r * c, r * s, z)));
        }
        rings.push(ring);
    }

    for ir in 0..n_rings {
        for j in 0..segs {
            let nj = (j + 1) % segs;
            m.add_face(
                smallvec![rings[ir][j], rings[ir][nj], rings[ir + 1][nj], rings[ir + 1][j]],
                op_id,
                Some("thread"),
            );
        }
    }
    let bot_rev: smallvec::SmallVec<[usize; 4]> = rings[0].iter().rev().copied().collect();
    m.add_face(bot_rev, op_id, Some("bottom"));
    let top_f: smallvec::SmallVec<[usize; 4]> = rings
        .last()
        .expect("loft produces at least two rings")
        .iter()
        .copied()
        .collect();
    m.add_face(top_f, op_id, Some("top"));
    m.ensure_outward_winding();
    Ok(m)
}

/// Sweep an arbitrary closed 2D cross-section polygon along a 3D polyline using twist-free
/// parallel transport frames and miter joints (ideal for I-beams, channels, gaskets, rails, handles).
pub fn make_sweep(
    profile_2d: &[(f64, f64)],
    path: &[Vec3],
    closed: bool,
    op_id: u32,
) -> Result<PolyMesh, String> {
    if profile_2d.len() < 3 {
        return Err("sweep requires a 2D profile with at least 3 points".into());
    }
    if path.len() < 2 {
        return Err("sweep requires a 3D path with at least 2 points".into());
    }
    // Profile y points up (+Z on a path along +X), like Blender's bevel object.
    let flipped: Vec<(f64, f64)> = profile_2d.iter().map(|&(x, y)| (x, -y)).collect();
    let profile_2d = &flipped[..];
    // Ensure CCW profile in 2D
    let mut area2 = 0.0;
    let np = profile_2d.len();
    for i in 0..np {
        let (x0, y0) = profile_2d[i];
        let (x1, y1) = profile_2d[(i + 1) % np];
        area2 += x0 * y1 - x1 * y0;
    }
    let rev = area2 < 0.0;
    let prof: Vec<(f64, f64)> = if rev {
        profile_2d.iter().rev().copied().collect()
    } else {
        profile_2d.to_vec()
    };

    let mut m = PolyMesh::new();
    let rings = add_sweep_rings(&mut m, path, closed, Vec3::Z, "sweep", &|_| prof.clone())?;
    sweep_walls_and_caps(&mut m, &rings, closed, rev, op_id);
    m.ensure_outward_winding();
    Ok(m)
}

/// The walls (tag `sweep`) and, on an open path, the flat caps (`cap_start`, `cap_end`) of a
/// closed profile swept through `rings`, with Blender's bevel-object UVs: U = path point /
/// (points - 1) (a closed path: / points), V = profile point / profile points in the order the
/// profile was given (`rev`: the rings run the other way), the caps taking Blender's cap rule.
pub(crate) fn sweep_walls_and_caps(m: &mut PolyMesh, rings: &[Vec<usize>], closed: bool, rev: bool, op_id: u32) {
    let n = rings.len();
    let np = rings[0].len();
    let seg_count = if closed { n } else { n - 1 };
    // Blender's index of ring point j, and of the pair (j, j + 1) along a wall face.
    let pair = |j: usize| if rev { crate::gen_uvs::reversed_pair(j, np) } else { (j, j + 1) };
    let cap_k = |j: usize| if rev { np - 1 - j } else { j };
    for i in 0..seg_count {
        let ni = (i + 1) % n;
        for j in 0..np {
            let nj = (j + 1) % np;
            let (bj, bn) = pair(j);
            let uv = |a: usize, b: usize| crate::gen_uvs::surf(a, seg_count, b, np);
            let fi = m.add_face(
                smallvec![rings[i][j], rings[ni][j], rings[ni][nj], rings[i][nj]],
                op_id,
                Some("sweep"),
            );
            crate::gen_uvs::set(m, fi, vec![uv(i, bj), uv(i + 1, bj), uv(i + 1, bn), uv(i, bn)]);
        }
    }
    if !closed {
        let start_cap: smallvec::SmallVec<[usize; 4]> = rings[0].iter().copied().collect();
        let fs = m.add_face(start_cap, op_id, Some("cap_start"));
        crate::gen_uvs::set(m, fs, (0..np).map(|j| crate::gen_uvs::cap(cap_k(j), np)).collect());
        let end_cap: smallvec::SmallVec<[usize; 4]> = rings[n - 1].iter().rev().copied().collect();
        let fe = m.add_face(end_cap, op_id, Some("cap_end"));
        crate::gen_uvs::set(m, fe, (0..np).rev().map(|j| crate::gen_uvs::cap(cap_k(j), np)).collect());
    }
}

/// Watertight 3D extruded block-stroke typography centered in XY, resting on z in [0, depth].
/// Supports A-Z, 0-9, '-', '.', '_', ':' and spaces for embossed/debossed CAD labels.
pub fn make_text_3d(text: &str, height: f64, depth: f64, op_id: u32) -> Result<PolyMesh, String> {
    if text.trim().is_empty() {
        return Err("text3d requires non-empty text".into());
    }
    if text.chars().count() > 64 {
        return Err("text3d exceeds maximum of 64 characters".into());
    }
    if !height.is_finite() || !depth.is_finite() || height <= 1e-5 || depth <= 1e-5 {
        return Err("text3d height and depth must be positive".into());
    }
    let glyph = |ch: char| -> [u8; 7] {
        match ch.to_ascii_uppercase() {
            'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
            'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
            'C' => [0b01111, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b01111],
            'D' => [0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110],
            'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
            'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
            'G' => [0b01111, 0b10000, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110],
            'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
            'I' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b11111],
            'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b10010, 0b10010, 0b01100],
            'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
            'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
            'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
            'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
            'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
            'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
            'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
            'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
            'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
            'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
            'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
            'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
            'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
            'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
            'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
            'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
            '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
            '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
            '2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
            '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
            '4' => [0b10010, 0b10010, 0b10010, 0b11111, 0b00010, 0b00010, 0b00010],
            '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
            '6' => [0b01110, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b01110],
            '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
            '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
            '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110],
            '-' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
            '.' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100],
            '_' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b11111],
            ':' => [0b00000, 0b00100, 0b00100, 0b00000, 0b00100, 0b00100, 0b00000],
            _ => [0; 7],
        }
    };

    let chars: Vec<char> = text.chars().collect();
    // A character outside the built-in 5x7 font would render as a blank cell: refuse it by name
    // instead of silently dropping part of the text.
    let mut unsupported: Vec<char> = Vec::new();
    for &ch in &chars {
        if ch != ' ' && glyph(ch) == [0; 7] && !unsupported.contains(&ch) {
            unsupported.push(ch);
        }
    }
    if !unsupported.is_empty() {
        let list: Vec<String> = unsupported
            .iter()
            .map(|c| if c.is_control() { format!("'{}'", c.escape_default()) } else { format!("'{c}'") })
            .collect();
        return Err(format!(
            "text3d: unsupported character(s) {} (the built-in font has A-Z, 0-9, space and - . _ : only)",
            list.join(" ")
        ));
    }
    let cell = height / 7.0;
    let pitch_x = cell * 6.0;
    let total_w = (chars.len() as f64) * pitch_x - cell;
    let x_off = -0.5 * total_w;
    let y_off = -0.5 * height;

    // Emit merged horizontal pixel runs as disjoint watertight bars with a 4% inter-row gap
    // so adjacent rows never share non-manifold edges.
    let mut out = PolyMesh::new();
    let gap = cell * 0.04;
    for (ci, &ch) in chars.iter().enumerate() {
        let rows = glyph(ch);
        let gx = x_off + (ci as f64) * pitch_x;
        for (ry, &bits) in rows.iter().enumerate() {
            let mut col = 0usize;
            while col < 5 {
                if (bits >> (4 - col)) & 1 == 0 {
                    col += 1;
                    continue;
                }
                let start = col;
                while col < 5 && ((bits >> (4 - col)) & 1) != 0 {
                    col += 1;
                }
                let run_w = ((col - start) as f64) * cell - gap;
                let bar_h = cell - gap;
                let cx = gx + ((start as f64) + 0.5 * ((col - start) as f64)) * cell;
                let cy = y_off + ((6 - ry) as f64 + 0.5) * cell;
                let mut bar = make_box(run_w, bar_h, depth, op_id);
                if crate::gen_uvs::on() {
                    bar_uvs(&mut bar);
                }
                bar.translate(Vec3::new(cx, cy, depth * 0.5));
                out.append_mesh(&bar);
            }
        }
    }
    if out.faces.is_empty() {
        return Err("text3d produced no visible glyphs".into());
    }
    out.tag_all_faces("text");
    Ok(out)
}

/// Blender's Text UVs on one bar of the block font (a box centred on the origin), as an
/// extruded outline: the walls U = corner / 4 round the bar's outline in Blender's clockwise
/// order, V 0 at the bottom and 1 at the top; the caps take Blender's cap rule.
fn bar_uvs(bar: &mut PolyMesh) {
    // Marmor's counter-clockwise corner order from (-x, -y); Blender's index is 3 - k.
    let corner = |p: Vec3| -> usize {
        match (p.x > 0.0, p.y > 0.0) {
            (false, false) => 0,
            (true, false) => 1,
            (true, true) => 2,
            (false, true) => 3,
        }
    };
    for fi in 0..bar.faces.len() {
        let vs: Vec<Vec3> = bar.faces[fi].verts.iter().map(|&v| bar.verts[v]).collect();
        let a: Vec<usize> = vs.iter().map(|&p| 3 - corner(p)).collect();
        let lvl: Vec<usize> = vs.iter().map(|p| usize::from(p.z > 0.0)).collect();
        let uvs: Vec<[f32; 2]> = if lvl.iter().all(|&l| l == lvl[0]) {
            a.iter().map(|&k| crate::gen_uvs::cap(k, 4)).collect()
        } else {
            let seam = a.contains(&0) && a.contains(&3);
            a.iter().zip(&lvl).map(|(&k, &l)| crate::gen_uvs::surf(if seam && k == 0 { 4 } else { k }, 4, l, 1)).collect()
        };
        bar.faces[fi].uvs = uvs;
    }
}

/// Watertight involute-approximated metric spur gear aligned with Z, centered at origin
/// (`z in [-height/2, +height/2]`), with tooth 0 centered on the +X axis (angle 0).
///
/// Two meshing gears of the same `module` with tooth counts `z1` and `z2` placed at center
/// distance `module * (z1 + z2) / 2` (with gear 2 rotated by `180 / z2` deg for even `z2`)
/// mesh cleanly with positive clearance.
pub fn make_gear(
    teeth: usize,
    module: f64,
    height: f64,
    pressure_angle_deg: f64,
    bore: f64,
    op_id: u32,
) -> Result<PolyMesh, String> {
    if !(4..=200).contains(&teeth) {
        return Err(format!("gear: teeth must be in 4..=200 (got {teeth})"));
    }
    if !module.is_finite() || module <= 1e-6 {
        return Err(format!("gear: module must be finite and > 0 (got {module})"));
    }
    if !height.is_finite() || height <= 1e-6 {
        return Err(format!("gear: height must be finite and > 0 (got {height})"));
    }
    if !pressure_angle_deg.is_finite() || !(5.0..=45.0).contains(&pressure_angle_deg) {
        return Err(format!(
            "gear: pressure_angle must be in 5..=45 degrees (got {pressure_angle_deg})"
        ));
    }
    if !bore.is_finite() || bore < 0.0 {
        return Err(format!("gear: bore radius must be finite and >= 0 (got {bore})"));
    }

    let z = teeth as f64;
    let rp = module * z * 0.5;
    let addendum = module;
    let dedendum = 1.25 * module;
    let ra = rp + addendum;
    let rf = (rp - dedendum).fmax(0.1 * rp);
    let alpha = pressure_angle_deg.to_radians();
    let rb = rp * alpha.fcos();

    if bore > 0.0 && bore >= rf - 1e-4 {
        return Err(format!(
            "gear: bore radius ({bore:.4}) must be smaller than root radius ({rf:.4})"
        ));
    }

    let inv_p = alpha.ftan() - alpha;
    // Standard circumferential backlash per gear (~0.04 * module) ensures meshing teeth clear cleanly.
    let backlash_half_ang = (0.04 * module) / (2.0 * rp);
    let half_tooth_ang = (PI / (2.0 * z)) - backlash_half_ang;
    let half_pitch = PI / z;
    let max_half_ang = half_pitch * 0.92;
    let min_tip_ang = (half_pitch * 0.06).fmin(0.01);

    let inv_at_r = |r: f64| -> f64 {
        if r <= rb {
            0.0
        } else {
            let phi = (rb / r).clamp(-1.0, 1.0).facos();
            phi.ftan() - phi
        }
    };
    let raw_half_ang = |r: f64| -> f64 { half_tooth_ang + inv_p - inv_at_r(r) };

    let r_start = rb.fmax(rf);
    // Truncate tip radius if flanks would otherwise cross (extreme low-tooth / high-pressure-angle gears).
    let r_tip = if raw_half_ang(ra) >= min_tip_ang {
        ra
    } else {
        let mut lo = r_start;
        let mut hi = ra;
        for _ in 0..24 {
            let mid = 0.5 * (lo + hi);
            if raw_half_ang(mid) >= min_tip_ang {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        lo
    };

    let has_root_step = rf < rb - 1e-6 * module;
    let n_flank: usize = if teeth <= 64 { 4 } else { 3 };
    let mut flank_samples: Vec<(f64, f64)> = Vec::with_capacity(n_flank);
    for j in 0..n_flank {
        let t = (j as f64) / ((n_flank - 1) as f64);
        let r = r_start + t * (r_tip - r_start);
        let ang = raw_half_ang(r).clamp(min_tip_ang, max_half_ang);
        flank_samples.push((r, ang));
    }
    let root_ang = flank_samples[0].1;
    let tip_ang = flank_samples[n_flank - 1].1;
    // Only emit arc midpoints when arc curvature clearly exceeds self-intersection plane_eps (1e-7 * scale).
    let emit_valley_mid = (half_pitch - root_ang) > 0.015;
    let emit_tip_mid = tip_ang > 0.015;
    let pts_per_tooth = (if emit_valley_mid { 1 } else { 0 })
        + (if has_root_step { 2 } else { 0 })
        + 2 * n_flank
        + (if emit_tip_mid { 1 } else { 0 });
    let mut profile: Vec<(f64, f64)> = Vec::with_capacity(teeth * pts_per_tooth);

    for k in 0..teeth {
        let theta_c = 2.0 * PI * (k as f64) / z;
        // Valley midpoint on root circle (when wide enough to avoid near-collinear slivers)
        if emit_valley_mid {
            let (sv, cv) = (theta_c - half_pitch).fsin_cos();
            profile.push((rf * cv, rf * sv));
        }

        // Lower root corner (when root circle lies below base circle)
        if has_root_step {
            let (sr, cr) = (theta_c - root_ang).fsin_cos();
            profile.push((rf * cr, rf * sr));
        }

        // Lower involute flank (from r_start up to r_tip)
        for &(r, ang) in &flank_samples {
            let (s, c) = (theta_c - ang).fsin_cos();
            profile.push((r * c, r * s));
        }

        // Tip midpoint (places tooth 0 tip cleanly at (r_tip, 0) on +X when arc is wide enough)
        if emit_tip_mid {
            let (st, ct) = theta_c.fsin_cos();
            profile.push((r_tip * ct, r_tip * st));
        }

        // Upper involute flank (from r_tip down to r_start)
        for &(r, ang) in flank_samples.iter().rev() {
            let (s, c) = (theta_c + ang).fsin_cos();
            profile.push((r * c, r * s));
        }

        // Upper root corner
        if has_root_step {
            let (sr, cr) = (theta_c + root_ang).fsin_cos();
            profile.push((rf * cr, rf * sr));
        }
    }

    let hz = height * 0.5;
    if bore > 0.0 {
        let bore_segs = 32usize;
        let mut hole = Vec::with_capacity(bore_segs);
        for i in 0..bore_segs {
            let a = 2.0 * PI * (i as f64) / (bore_segs as f64);
            let (s, c) = a.fsin_cos();
            hole.push((bore * c, bore * s));
        }
        crate::curves::make_extrude_2d_with_holes(&profile, &[hole], -hz, hz, op_id)
    } else {
        make_extrude_2d(&profile, -hz, hz, op_id)
    }
}

/// A turn with cos(turn / 2) below this doubles back on itself: its miter would be over a million
/// times the cross-section, too long for the self-intersection test (tolerance 1e-7 of the part's
/// size) to still resolve the cross-section.
const MIN_MITER_COS: f64 = 1e-6;

/// Adds the cross-section rings of a polyline sweep with miter joints to `m` and returns their
/// vertex indices, one ring per path point (shared by `make_tube`, `make_sweep` and
/// `curves::make_sweep_advanced`). `section(i)` is the 2D cross-section at path point `i`; `path`
/// has at least 2 points.
///
/// Each segment carries a frame, turned from the previous segment's by the minimal rotation between
/// their directions, so a straight run never twists, even on a non-planar path. The first frame is
/// built for the direction at point 0 (the first segment of an open path, `p[1] - p[n-1]` on a
/// closed one): its normal is `direction x up`, or `direction x X` within about 26 degrees of the
/// `up` axis. At a turn the ring lies on the miter plane, through the point and normal to the
/// bisector of the two segment directions: each cross-section point is placed in its segment's
/// frame and slid along the segment onto that plane. Both runs then keep their exact cross-section
/// up to the joint and meet in the same ring, which is stretched by 1 / cos(turn / 2) across the
/// bend.
///
/// Errors name what cannot be built instead of returning a folded solid: a duplicate point, a turn
/// that doubles back (it has no miter plane), and a segment too short for the miters at its ends.
pub(crate) fn add_sweep_rings(
    m: &mut PolyMesh,
    path: &[Vec3],
    closed: bool,
    up: Vec3,
    what: &str,
    section: &dyn Fn(usize) -> Vec<(f64, f64)>,
) -> Result<Vec<Vec<usize>>, String> {
    let n = path.len();
    let seg_count = if closed { n } else { n - 1 };
    let mut dirs = Vec::with_capacity(seg_count);
    for k in 0..seg_count {
        let d = (path[(k + 1) % n] - path[k]).normalized();
        if d.len_sq() < 1e-12 {
            return Err(format!("{what} path contains duplicate adjacent points"));
        }
        dirs.push(d);
    }
    // `normal` turned by the minimal rotation from direction `from` to `to` (None if parallel).
    let turn = |normal: Vec3, from: Vec3, to: Vec3| {
        let axis = from.cross(to);
        let sin_a = axis.len();
        let angle = sin_a.fatan2(from.dot(to).clamp(-1.0, 1.0));
        (sin_a > 1e-9).then(|| rodrigues(normal, axis / sin_a, angle).normalized())
    };
    // The first frame is built for the direction at point 0 and turned onto the first segment. On a
    // closed path that direction is `p[1] - p[n-1]`, which keeps the profile's roll against the loop.
    let seed = if closed { (path[1] - path[n - 1]).normalized() } else { dirs[0] };
    let seed = if seed.len_sq() < 1e-12 { dirs[0] } else { seed };
    let mut normal = if seed.dot(up).abs() < 0.9 {
        seed.cross(up).normalized()
    } else {
        seed.cross(Vec3::X).normalized()
    };
    normal = turn(normal, seed, dirs[0]).unwrap_or(normal);
    let mut binormal = dirs[0].cross(normal).normalized();
    let mut frames = Vec::with_capacity(seg_count);
    frames.push((normal, binormal));
    for k in 1..seg_count {
        if let Some(turned) = turn(normal, dirs[k - 1], dirs[k]) {
            normal = turned;
            binormal = dirs[k].cross(normal).normalized();
        }
        frames.push((normal, binormal));
    }
    // A closed path: parallel transport around the loop can come back rolled against the first
    // frame (the loop's holonomy), which would twist the closing segment. Spread the opposite
    // roll evenly over all segments so the seam matches.
    if closed && seg_count >= 3 {
        let back = turn(frames[seg_count - 1].0, dirs[seg_count - 1], dirs[0]).unwrap_or(frames[seg_count - 1].0);
        let n0 = frames[0].0;
        let phi = n0.cross(back).dot(dirs[0]).fatan2(n0.dot(back));
        if phi.abs() > 1e-9 {
            for (k, f) in frames.iter_mut().enumerate() {
                let a = -phi * k as f64 / seg_count as f64;
                let nk = rodrigues(f.0, dirs[k], a).normalized();
                *f = (nk, dirs[k].cross(nk).normalized());
            }
        }
    }

    let mut rings: Vec<Vec<Vec3>> = Vec::with_capacity(n);
    for (i, &origin) in path.iter().enumerate() {
        // The ring comes from the segment leaving the point; an open path's last point has none.
        let k = if closed || i + 1 < n { i } else { i - 1 };
        let incoming = if closed {
            Some(dirs[(i + n - 1) % n])
        } else if i > 0 && i + 1 < n {
            Some(dirs[i - 1])
        } else {
            None
        };
        let mut miter = None;
        if let Some(d_in) = incoming {
            let bisector = d_in + dirs[k];
            if 0.5 * bisector.len() < MIN_MITER_COS {
                return Err(format!(
                    "{what}: path turns back on itself at ({}, {}, {}): a 180-degree turn has no miter joint (widen the U-turn with an extra point)",
                    origin.x, origin.y, origin.z
                ));
            }
            if d_in.cross(dirs[k]).len() > 1e-9 {
                miter = Some(bisector.normalized());
            }
        }
        let (normal, binormal, dir) = (frames[k].0, frames[k].1, dirs[k]);
        let ring = section(i).into_iter().map(|(x, y)| match miter {
            None => origin + normal * x + binormal * y,
            Some(plane) => {
                let o = normal * x + binormal * y;
                origin + o - dir * (o.dot(plane) / dir.dot(plane))
            }
        });
        rings.push(ring.collect());
    }

    // A miter that reaches past the far end of its segment makes some cross-section point run
    // backwards along the segment, folding the solid over itself between two rings. The
    // triangle-pair self-intersection test can miss such a fold, so it is refused here.
    for k in 0..seg_count {
        let (a, b) = (path[k], path[(k + 1) % n]);
        let min_run = 1e-9 * (b - a).len();
        if rings[k].iter().zip(&rings[(k + 1) % n]).any(|(p, q)| (*q - *p).dot(dirs[k]) <= min_run) {
            return Err(format!(
                "{what}: the segment from ({}, {}, {}) to ({}, {}, {}) is too short for the miter joints at its ends, so the sweep self-intersects (lengthen it, soften the turn or shrink the cross-section)",
                a.x, a.y, a.z, b.x, b.y, b.z
            ));
        }
    }
    Ok(rings.into_iter().map(|ring| ring.into_iter().map(|p| m.add_vert(p)).collect()).collect())
}

fn rodrigues(v: Vec3, axis: Vec3, angle: f64) -> Vec3 {
    let (s, c) = angle.fsin_cos();
    v * c + axis.cross(v) * s + axis * (axis.dot(v) * (1.0 - c))
}
