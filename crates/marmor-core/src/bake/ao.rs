//! One ambient-occlusion map for a whole model, on a second UV set that covers every face once.
//!
//! A texture that repeats cannot hold the shadows where parts meet, and an atlas sharp enough for
//! a building would be enormous. Those shadows are soft, so a few texels per decimetre are enough:
//! one small map does for all of it. glTF reads it through `occlusionTexture.texCoord = 1`, and an
//! engine can put its baked light on the same UVs, since nothing overlaps there.

use super::{band_cells, is_see_through, lerp3, parallel, place_islands, unfold, unwrap_islands, Cell, Island, MIN_SIDE};
use crate::bvh::TriBvh;
use crate::fmath::Fmath;
use crate::geomask;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use crate::paint::cell_rand;
use crate::texture::{MaterialMaps, Texture};
use crate::hash::HashMap;
use std::sync::Arc;

/// Name of the second UV map.
pub const UV_MAP: &str = "AO";
/// Texels per metre to ask for when no size is given: 3 cm each, finer than the shadows are soft.
pub const TEXELS_PER_METRE: f64 = 32.0;
/// Sub-texel positions per texel, each with its own rays.
const SUB: [[f64; 2]; 4] = [[0.375, 0.125], [0.875, 0.375], [0.125, 0.625], [0.625, 0.875]];

#[derive(Debug, Clone)]
pub struct AoOptions {
    /// Name of the image.
    pub name: String,
    /// Side in pixels (`None`: from the size of the surface, for `wanted` texels per metre).
    pub resolution: Option<usize>,
    pub wanted: f64,
    /// Largest side that may be chosen.
    pub largest: usize,
    /// Largest side to grow to when the gaps between many little pieces need the room.
    pub growth: usize,
    /// Length of a model unit in metres.
    pub metres: f64,
    /// Farthest an occluder counts (`None`: [`reach`]).
    pub distance: Option<f64>,
    /// Rays per sub-texel position (four of them per texel); the noise they leave is smoothed.
    pub rays: u32,
    /// How much of the shadow the material shows, 0 to 1.
    pub strength: f32,
}

#[derive(Debug, Clone)]
pub struct AoReport {
    pub resolution: usize,
    pub islands: usize,
    /// Texels per model unit.
    pub density: f64,
    /// Share of the image that is used.
    pub coverage: f64,
    pub distance: f64,
}

/// The islands of one mesh, and per face the number of the flat piece it lies on.
type Unfolded = (Vec<Island>, Vec<u32>);

/// How far an occluder counts by default: a fifth of the model, and at most 2.5 m, past which a
/// closed room would only turn grey as a whole.
pub fn reach(diag: f64, metres: f64) -> f64 {
    (diag * 0.2).fmin(2.5 / metres)
}

/// Colour images with a sheet's own fine occlusion worked in, by the keys of the two images.
pub type Folded = HashMap<(u64, u64), Arc<Texture>>;

/// Bake the occlusion of `meshes` into one map and make their materials read it. Meshes with the
/// same number in `sets` shade each other; one that moves has a number of its own and shades only
/// itself. `around`: what else shades them, each with the set it shades. Faces that already have
/// occlusion of their own from a bake keep it. `None`: no material would use the map.
pub fn bake(meshes: &mut [PolyMesh], sets: &[usize], around: &[(&PolyMesh, usize)], o: &AoOptions, folded: &mut Folded) -> Result<Option<AoReport>, String> {
    let wants = |m: &crate::mesh::Material| !is_see_through(m) && m.maps.as_ref().is_none_or(|x| x.occlusion.is_none() || x.shared);
    if o.rays == 0 || !meshes.iter().any(|m| m.faces.iter().any(|f| m.materials.get(f.mat_id as usize).is_some_and(wants))) {
        return Ok(None);
    }
    let see = |m: &PolyMesh, f: usize| super::material_of(m, f).is_some_and(is_see_through);
    let faces: Vec<Vec<usize>> = meshes.iter().map(|m| (0..m.faces.len()).filter(|&f| !see(m, f)).collect()).collect();
    let area: f64 = meshes.iter().zip(&faces).map(|(m, fs)| fs.iter().map(|&f| m.face_area(f)).sum::<f64>()).sum();
    let diag = meshes.iter().fold(crate::math::Aabb::empty(), |mut b, m| { m.verts.iter().for_each(|v| b.include(*v)); b }).size().len();
    let distance = o.distance.unwrap_or_else(|| reach(diag, o.metres));

    // Nothing overlaps on the second set, so every face gets its own place.
    let targets: Vec<&PolyMesh> = meshes.iter().collect();
    let mut side = o.resolution.unwrap_or_else(|| {
        let want = (area * o.metres * o.metres * 2.0).sqrt() * o.wanted;
        (want.ceil() as usize).next_power_of_two().clamp(256.min(o.largest), o.largest)
    });
    if side < MIN_SIDE {
        return Err(format!("the occlusion map must be at least {MIN_SIDE} px wide (got {side})"));
    }
    // What casts the shadow: everything of the same set, which for a moving part is the part itself.
    let worlds = parallel(sets.iter().max().map_or(1, |m| m + 1), |s| {
        let all = targets.iter().zip(sets).map(|(m, k)| (*m, *k)).chain(around.iter().copied());
        let own: Vec<&PolyMesh> = all.filter(|x| x.1 == s).map(|x| x.0).collect();
        occluders(&own, distance)
    });
    let world = |k: usize| &worlds[sets[k]];

    // Texels per unit to expect, for the choice of what to join.
    let guess = ((side * side) as f64 * 0.6 / area.fmax(1e-300)).sqrt().fmin(o.wanted * o.metres);
    let pieces: Vec<Result<Unfolded, String>> = parallel(targets.len(), |k| {
        let m = targets[k];
        let mut flat = unwrap_islands(m, &faces[k], k as u32, 1.0)?;
        let mut label = vec![0; m.faces.len()];
        for (i, isl) in flat.iter_mut().enumerate() {
            isl.corners.iter().for_each(|c| label[c.1 as usize] = i as u32);
            if !in_sight(m, isl, world(k), distance, 0.5 / guess) {
                shrink(isl, 0.05);
            }
        }
        Ok((unfold::join(m, flat, guess, side as f64 * 0.9), label))
    });
    let (mut islands, mut labels, mut count) = (Vec::new(), Vec::new(), 0);
    for p in pieces {
        let (isl, mut label) = p?;
        let most = label.iter().max().map_or(0, |m| m + 1);
        label.iter_mut().for_each(|l| *l += count);
        count += most;
        islands.extend(isl);
        labels.push(label);
    }
    let atlas = loop {
        match place_islands(&targets, &faces, &islands, side, Some(4)) {
            Ok(a) => break a,
            Err(_) if side * 2 <= o.growth => side *= 2,
            Err(e) => return Err(format!("occlusion map: {e}")),
        }
    };

    let (mut cells, mut feet, mut area2) = (Vec::new(), Vec::new(), 0.0);
    for (k, m) in targets.iter().enumerate() {
        let normals = m.compute_corner_normals();
        let tris = m.export_triangles()?;
        for (fi, f) in m.faces.iter().enumerate() {
            let Some(uv) = &atlas.uvs[k][fi] else { continue };
            for t in tris[fi].iter() {
                let p = t.map(|c| m.verts[f.verts[c]]);
                let px = t.map(|c| [uv[c][0] as f64 * side as f64, (1.0 - uv[c][1] as f64) * side as f64]);
                let a2 = 0.5 * ((px[1][0] - px[0][0]) * (px[2][1] - px[0][1]) - (px[2][0] - px[0][0]) * (px[1][1] - px[0][1])).abs();
                let a3 = 0.5 * (p[1] - p[0]).cross(p[2] - p[0]).len();
                if a2 <= 1e-9 || a3 <= 0.0 {
                    continue;
                }
                area2 += a2;
                feet.push(((a3 / a2).sqrt(), a3));
                split_cell(Cell { p, n: t.map(|c| normals[fi][c]), tangent: [[0.0; 4]; 3], px, same: None, target: k as u32, island: labels[k][fi], foot: (a3 / a2).sqrt() }, &mut cells);
            }
        }
    }
    if cells.is_empty() {
        return Ok(None);
    }

    let shade = render(&cells, side, |c, b, turn| {
        let ng = (c.p[1] - c.p[0]).cross(c.p[2] - c.p[0]).normalized();
        let n = lerp3(&c.n, b).normalized();
        // A normal bent over an edge must not look under the face it belongs to.
        let n = if n.dot(ng) > 0.05 { n } else { ng };
        geomask::open_sky(world(c.target as usize), lerp3(&c.p, b), n, ng, distance, c.foot * 0.5, o.rays, turn)
    });
    let grey: Vec<u8> = shade.iter().map(|&v| ((1.0 - v).clamp(0.0, 1.0) * 255.0).round() as u8).collect();
    let image = Arc::new(Texture::from_grey(&o.name, side, side, &grey));

    for (m, uvs) in meshes.iter_mut().zip(atlas.uvs) {
        crate::marks::set_second_uvs(m, UV_MAP, uvs.into_iter().map(Option::unwrap_or_default).collect());
        for mat in m.materials.iter_mut().filter(|m| wants(m)) {
            let mut maps = mat.maps.as_ref().map_or_else(MaterialMaps::default, |x| (**x).clone());
            fold(&mut maps, folded);
            maps.occlusion = Some(Arc::clone(&image));
            maps.occlusion_uv2 = true;
            maps.ao_strength = o.strength;
            mat.maps = Some(Arc::new(maps));
        }
    }
    // The median: pieces nobody sees were made small.
    feet.sort_by(|a, b| a.0.total_cmp(&b.0));
    let half = feet.iter().map(|f| f.1).sum::<f64>() * 0.5;
    let mut run = 0.0;
    let density = feet.iter().find(|f| { run += f.1; run >= half }).map_or(0.0, |f| 1.0 / f.0);
    Ok(Some(AoReport { resolution: side, islands: atlas.islands, density, coverage: (area2 / (side * side) as f64).fmin(1.0), distance }))
}

/// The opaque faces of `meshes` for ray tests. A wall of a few long triangles gives boxes that all
/// lie over each other, and every ray would look into each; short ones do not.
fn occluders(meshes: &[&PolyMesh], distance: f64) -> TriBvh {
    let mut out = PolyMesh::new();
    for m in meshes {
        for (fi, f) in m.faces.iter().enumerate().filter(|(fi, _)| !super::material_of(m, *fi).is_some_and(is_see_through)) {
            let mut open: Vec<[Vec3; 3]> = m.triangulate_face_corners(fi).iter().map(|t| t.map(|c| m.verts[f.verts[c]])).collect();
            while let Some(t) = open.pop() {
                let (k, long) = (0..3).map(|k| (k, (t[(k + 1) % 3] - t[k]).len())).fold((0, 0.0), |a, b| if b.1 > a.1 { b } else { a });
                let [a, b, c] = [t[k], t[(k + 1) % 3], t[(k + 2) % 3]];
                if long > distance && out.faces.len() < 4_000_000 {
                    let mid = (a + b) * 0.5;
                    open.extend([[a, mid, c], [mid, b, c]]);
                } else {
                    let v = [a, b, c].map(|p| out.add_vert(p));
                    out.add_face(smallvec::SmallVec::from_slice(&v), 0, None);
                }
            }
        }
    }
    TriBvh::build(&out)
}

/// Cut a triangle that is long in the image, so that no texels far from it are looked at.
fn split_cell(c: Cell, out: &mut Vec<Cell>) {
    let len = |k: usize| (c.px[(k + 1) % 3][0] - c.px[k][0]).fhypot(c.px[(k + 1) % 3][1] - c.px[k][1]);
    let k = (1..3).fold(0, |a, b| if len(b) > len(a) { b } else { a });
    if len(k) <= 24.0 {
        out.push(c);
        return;
    }
    let j = (k + 1) % 3;
    let half = |from: usize| {
        let (mut p, mut n, mut px) = (c.p, c.n, c.px);
        p[from] = (c.p[k] + c.p[j]) * 0.5;
        n[from] = (c.n[k] + c.n[j]) * 0.5;
        px[from] = [(c.px[k][0] + c.px[j][0]) * 0.5, (c.px[k][1] + c.px[j][1]) * 0.5];
        Cell { p, n, px, tangent: c.tangent, same: c.same, target: c.target, island: c.island, foot: c.foot }
    };
    split_cell(half(k), out);
    split_cell(half(j), out);
}

/// Can any of an island be seen? Backs of plates, feet on the floor and the inside of hollow walls
/// need no texels: nearly every ray from there ends close by.
fn in_sight(m: &PolyMesh, isl: &Island, world: &TriBvh, distance: f64, gap: f64) -> bool {
    let faces: Vec<usize> = isl.corners.iter().filter(|c| c.2 == 0).map(|c| c.1 as usize).collect();
    let step = faces.len().div_ceil(48);
    faces.iter().step_by(step).any(|&f| {
        let n = m.face_normal(f);
        m.triangulate_face_corners(f).iter().take(8).any(|t| {
            let p = t.map(|c| m.verts[m.faces[f].verts[c]]);
            // The middle, near the corners, and on a large face a spot about every half metre.
            let more = ((p[1] - p[0]).cross(p[2] - p[0]).len() * 40.0 / (distance * distance)).fmin(200.0) as u64;
            let fixed = [[0.34, 0.33, 0.33], [0.8, 0.1, 0.1], [0.1, 0.8, 0.1], [0.1, 0.1, 0.8]];
            let spots = (0..more).map(|i| {
                let (u, v) = (cell_rand(f as i64, 0, i, 0xA2).sqrt(), cell_rand(f as i64, 1, i, 0xA2));
                [1.0 - u, u * (1.0 - v), u * v]
            });
            fixed.into_iter().chain(spots).any(|b| geomask::open_sky(world, lerp3(&p, b), n, n, distance, gap, 16, 0.3).is_some_and(|v| v < 0.94))
        })
    })
}

fn shrink(isl: &mut Island, k: f64) {
    isl.pts.iter_mut().for_each(|p| *p = p.map(|v| v * k));
    isl.low = isl.low.map(|v| v * k);
    isl.size = isl.size.map(|v| v * k);
}

/// A material has room for one occlusion image. The sheet's own, which shades its joints and bolts,
/// moves into its colour image, where every light meets it.
fn fold(maps: &mut MaterialMaps, folded: &mut Folded) {
    let Some(own) = maps.occlusion.clone().filter(|_| !maps.occlusion_uv2) else { return };
    let key = (maps.base_color.as_ref().map_or(0, |t| t.key()), own.key());
    if let Some(t) = folded.get(&key) {
        maps.base_color = Some(Arc::clone(t));
    } else if let Some(t) = maps.colour_with_cavities() {
        let t = Arc::new(t);
        folded.insert(key, Arc::clone(&t));
        maps.base_color = Some(t);
    }
}

/// Walk the texels of `cells`. `at(cell, weights, turn)` gives the occlusion there, or `None` where
/// something lies on the surface; such texels take the value of the open ones around them, or a
/// plate on a wall would get a black outline.
fn render(cells: &[Cell], side: usize, at: impl Fn(&Cell, [f64; 3], f64) -> Option<f64> + Sync) -> Vec<f32> {
    const NONE: u32 = u32::MAX;
    let rows = 8;
    let bins = band_cells(cells, side, rows);
    // Per texel: sum, count, island (`NONE`: nobody's).
    let parts = parallel(bins.len(), |bi| {
        let y0 = bi * rows;
        let y1 = (y0 + rows).min(side);
        let mut out = vec![(0.0f32, 0u32, NONE); side * (y1 - y0)];
        let mut thin = Vec::new();
        for &ci in &bins[bi] {
            let c = &cells[ci as usize];
            let Some([xa, xb, ya, yb]) = c.span(side, y0, y1) else { continue };
            let mut seen = false;
            for y in ya..yb {
                for x in xa..xb {
                    for (s, d) in SUB.iter().enumerate() {
                        let b = c.bary(x as f64 + d[0], y as f64 + d[1]);
                        if b.iter().any(|v| *v < -1e-9) {
                            continue;
                        }
                        seen = true;
                        let t = &mut out[(y - y0) * side + x];
                        t.2 = c.island;
                        if let Some(v) = at(c, b, cell_rand(x as i64, y as i64, s as u64, 0xA1)) {
                            t.0 += v as f32;
                            t.1 += 1;
                        }
                    }
                }
            }
            if !seen {
                thin.push(ci);
            }
        }
        // Slivers between the sample positions still need a value of their own.
        for ci in thin {
            let c = &cells[ci as usize];
            let Some([xa, xb, ya, yb]) = c.span(side, y0, y1) else { continue };
            for y in ya..yb {
                for x in xa..xb {
                    let t = &mut out[(y - y0) * side + x];
                    let Some(b) = c.nearest(x as f64 + 0.5, y as f64 + 0.5, 0.75).filter(|_| t.2 == NONE) else { continue };
                    t.2 = c.island;
                    if let Some(v) = at(c, b, cell_rand(x as i64, y as i64, SUB.len() as u64, 0xA1)) {
                        *t = (v as f32, 1, c.island);
                    }
                }
            }
        }
        out
    });
    let flat: Vec<(f32, u32, u32)> = parts.into_iter().flatten().collect();
    let mut island: Vec<u32> = flat.iter().map(|t| t.2).collect();
    let mut value: Vec<f32> = flat.iter().map(|t| if t.1 > 0 { t.0 / t.1 as f32 } else { 0.0 }).collect();
    let mut known: Vec<bool> = flat.iter().map(|t| t.1 > 0).collect();
    // Covered texels first, inside their island only; then the gaps between the islands.
    for gaps in [false, true] {
        let mut edge: Vec<u32> = (0..flat.len() as u32).filter(|&i| known[i as usize]).collect();
        while !edge.is_empty() {
            let mut next = Vec::new();
            for i in edge.into_iter().map(|i| i as usize) {
                let (x, y) = (i % side, i / side);
                for (ok, j) in [(x > 0, i.wrapping_sub(1)), (x + 1 < side, i + 1), (y > 0, i.wrapping_sub(side)), (y + 1 < side, i + side)] {
                    if ok && !known[j] && (island[j] == island[i] || (gaps && island[j] == NONE)) {
                        (known[j], value[j], island[j]) = (true, value[i], island[i]);
                        next.push(j as u32);
                    }
                }
            }
            edge = next;
        }
    }
    // Smooth the ray noise inside each island: a 3 x 3 tent, then the same tent over texels 2 and 4
    // apart, which leaves out the ones that differ by more than noise can. Open walls come out
    // even, and the dark line where two parts meet stays.
    for (step, range) in [(1, f32::INFINITY), (2, 0.2), (4, 0.1)] {
        let rows: Vec<Vec<f32>> = parallel(side, |y| (0..side).map(|x| smooth(&value, &island, side, [x, y], step, range)).collect());
        value = rows.into_iter().flatten().collect();
    }
    value
}

/// The mean of the texels `step` apart around `[x, y]` that lie on the same island and differ by
/// less than `range`, near values counting most.
fn smooth(value: &[f32], island: &[u32], side: usize, [x, y]: [usize; 2], step: usize, range: f32) -> f32 {
    let i = y * side + x;
    let (mut sum, mut weight) = (value[i] * 4.0, 4.0);
    for (dy, ky) in [(-1isize, 1.0), (0, 2.0), (1, 1.0f32)] {
        for (dx, kx) in [(-1isize, 1.0), (0, 2.0), (1, 1.0f32)] {
            let at = |c: usize, d: isize| c.checked_add_signed(d * step as isize).filter(|&c| c < side);
            let Some(j) = at(x, dx).zip(at(y, dy)).map(|(u, v)| v * side + u).filter(|&j| j != i && island[j] == island[i]) else { continue };
            let off = (value[j] - value[i]) / range;
            let near = (1.0 - off * off).fmax(0.0);
            let k = kx * ky * near * near;
            sum += value[j] * k;
            weight += k;
        }
    }
    sum / weight
}

/// Does any material read the second UV set?
pub fn reads_second_set(m: &PolyMesh) -> bool {
    m.materials.iter().any(|x| x.maps.as_ref().is_some_and(|x| x.occlusion_uv2 && x.occlusion.is_some() || !x.detail.is_empty()))
}

/// Give `out`, made by appending `parts` one after the other, the parts' second UV set, which
/// joining drops.
pub fn carry_second_set(out: &mut PolyMesh, parts: &[&PolyMesh]) {
    if !parts.iter().any(|m| reads_second_set(m)) || parts.iter().map(|m| m.faces.len()).sum::<usize>() != out.faces.len() {
        return;
    }
    let mut uvs: Vec<Vec<[f32; 2]>> = Vec::with_capacity(out.faces.len());
    for m in parts {
        match crate::marks::second_uvs(m).filter(|_| reads_second_set(m)) {
            Some(l) => uvs.extend(l.iter().cloned()),
            None => uvs.resize(uvs.len() + m.faces.len(), Vec::new()),
        }
    }
    crate::marks::set_second_uvs(out, UV_MAP, uvs);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Material;

    fn wall() -> PolyMesh {
        let mut m = crate::primitives::make_box(4.0, 4.0, 0.2, 1);
        m.materials = vec![Material::default()];
        m
    }

    fn at(m: &PolyMesh, p: Vec3, n: Vec3) -> f32 {
        let uvs = crate::marks::second_uvs(m).expect("second set");
        let maps = m.materials[0].maps.as_ref().expect("maps");
        let img = maps.occlusion.as_ref().expect("occlusion");
        for (fi, f) in m.faces.iter().enumerate().filter(|(fi, _)| m.face_normal(*fi).dot(n) > 0.9) {
            for t in m.triangulate_face_corners(fi) {
                let q = t.map(|c| m.verts[f.verts[c]]);
                let (e1, e2, d) = (q[1] - q[0], q[2] - q[0], p - q[0]);
                let g = e1.cross(e2);
                let (v, w) = (d.cross(e2).dot(g) / g.len_sq(), e1.cross(d).dot(g) / g.len_sq());
                if d.dot(n).abs() < 1e-6 && v >= -1e-9 && w >= -1e-9 && v + w <= 1.0 + 1e-9 {
                    let uv = std::array::from_fn(|k| (uvs[fi][t[0]][k] as f64 * (1.0 - v - w) + uvs[fi][t[1]][k] as f64 * v + uvs[fi][t[2]][k] as f64 * w) as f32);
                    return img.sample(uv, 0)[0];
                }
            }
        }
        panic!("no face at {p:?}")
    }

    fn options() -> AoOptions {
        AoOptions { name: "ao".into(), resolution: Some(256), wanted: TEXELS_PER_METRE, largest: 256, growth: 256, metres: 1.0, distance: Some(1.0), rays: 32, strength: 1.0 }
    }

    #[test]
    fn corners_are_dark_and_open_floor_is_not() {
        let mut side = wall();
        side.verts.iter_mut().for_each(|v| *v = Vec3::new(2.1 + v.z, v.y, v.x + 2.0));
        let mut ms = [wall(), side];
        let r = bake(&mut ms, &[0, 0], &[], &options(), &mut Folded::default()).expect("bake").expect("map");
        assert!(r.density > 10.0 && (2..12).contains(&r.islands), "{r:?}");
        let (open, corner) = (at(&ms[0], Vec3::new(-1.0, 0.0, 0.1), Vec3::Z), at(&ms[0], Vec3::new(1.93, 0.0, 0.1), Vec3::Z));
        assert!(open > 0.97, "open floor {open}");
        assert!(corner < 0.72, "corner {corner}");
        // As a moving part the wall leaves no shadow behind.
        let mut ms = [wall(), ms[1].clone()];
        ms[1].materials = vec![Material::default()];
        bake(&mut ms, &[0, 1], &[], &options(), &mut Folded::default()).expect("bake").expect("map");
        assert!(at(&ms[0], Vec3::new(1.93, 0.0, 0.1), Vec3::Z) > 0.97);
    }

    #[test]
    fn a_plate_on_a_wall_has_no_black_outline() {
        let mut plate = crate::primitives::make_box(1.0, 1.0, 0.004, 2);
        plate.verts.iter_mut().for_each(|v| v.z += 0.1 + 0.005);
        plate.materials = vec![Material::default()];
        let mut ms = [wall(), plate];
        bake(&mut ms, &[0, 0], &[], &options(), &mut Folded::default()).expect("bake").expect("map");
        for x in [0.5, 0.51, 0.55, 0.7] {
            let v = at(&ms[0], Vec3::new(x, 0.1, 0.1), Vec3::Z);
            // Close by, the plate does take some light.
            assert!(v > if x < 0.55 { 0.8 } else { 0.9 }, "beside the plate at {x}: {v}");
        }
    }

    #[test]
    fn joining_keeps_the_second_uvs_of_detail_textures() {
        let (mut trunk, leaves) = (wall(), wall());
        let uvs: Vec<Vec<[f32; 2]>> = trunk.faces.iter().enumerate().map(|(i, f)| vec![[i as f32, 2.0]; f.verts.len()]).collect();
        crate::marks::set_second_uvs(&mut trunk, "detail", uvs.clone());
        let layer = crate::texture::Detail { color: None, normal: None, surface: None, over: crate::texture::Over::All, strength: 1.0, patch: None };
        trunk.materials[0].maps = Some(std::sync::Arc::new(crate::texture::MaterialMaps { detail: vec![layer], ..Default::default() }));
        let mut all = PolyMesh::new();
        [&trunk, &leaves].iter().for_each(|m| all.append_mesh(m));
        carry_second_set(&mut all, &[&trunk, &leaves]);
        assert_eq!(crate::marks::second_uvs(&all).expect("second set")[..uvs.len()], uvs);
    }

    #[test]
    fn second_uvs_cover_every_face_once_and_survive_joining() {
        let mut ms = [wall(), wall()];
        ms[1].verts.iter_mut().for_each(|v| v.z += 3.0);
        bake(&mut ms, &[0, 0], &[], &options(), &mut Folded::default()).expect("bake").expect("map");
        let mut all = PolyMesh::new();
        ms.iter().for_each(|m| all.append_mesh(m));
        carry_second_set(&mut all, &[&ms[0], &ms[1]]);
        let uvs = crate::marks::second_uvs(&all).expect("second set").to_vec();
        assert!(uvs.iter().zip(&all.faces).all(|(u, f)| u.len() == f.verts.len()));
        for (f, u) in all.faces.iter_mut().zip(uvs) {
            // Pieces unfolded against each other touch, and `f32` rounds them 1e-7 into each other;
            // at this scale the check lets that pass.
            f.uvs = u.iter().map(|q| q.map(|v| v * 0.25)).collect();
        }
        assert!(crate::uv_tools::overlaps(&all, None).0.is_empty());
    }
}
