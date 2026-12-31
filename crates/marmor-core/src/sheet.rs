//! Sheets: textures many surfaces share, at a real size. A tile repeats in both directions; a trim
//! sheet stacks strips that repeat along their length. Large models stay sharp up close with a few
//! of them, where one texture of their own would be spread too thin.
//!
//! A sheet is baked from parts modelled at real size, or taken from an author's images.

use crate::bake::{self, BakeOptions, MaskCache, UvMode};
use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::{Material, PolyMesh};
use crate::uv_lay::Strip;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct Sheet {
    pub name: String,
    pub material: Material,
    /// Model units the whole image covers, along u and v.
    pub size: [f64; 2],
    /// Empty for a tile.
    pub strips: Vec<Strip>,
}

impl Sheet {
    /// Texture pixels per model unit along u.
    pub fn density(&self) -> f64 {
        crate::texel::image_size(&self.material).map_or(0.0, |s| s.0 as f64 / self.size[0])
    }

    pub fn strip(&self, name: &str) -> Result<&Strip, String> {
        if self.strips.is_empty() {
            return Err(format!("'{}' is a tile, not a trim sheet; use uv_tile(\"{}\")", self.name, self.name));
        }
        let plain = name.trim_start_matches('_');
        self.strips.iter().find(|s| s.name == plain).ok_or_else(|| format!("sheet '{}' has no strip '{plain}' (it has {})", self.name, self.strip_names()))
    }

    pub fn strip_names(&self) -> String {
        self.strips.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", ")
    }

    /// A sheet from an author's images. `strips`: name, first and last pixel row from the top.
    pub fn from_images(name: &str, mut material: Material, size: [f64; 2], strips: &[(String, f64, f64)]) -> Result<Self, String> {
        let (w, h) = crate::texel::image_size(&material).ok_or("a sheet needs an image, e.g. color_map=\"metal.png\"")?;
        let (w, h) = (w as f64, h as f64);
        let mut list: Vec<Strip> = Vec::new();
        for (n, y0, y1) in strips {
            if !(*y0 >= 0.0 && y1 > y0 && *y1 <= h) {
                return Err(format!("strip '{n}': rows {y0} to {y1} are not inside the image, which is {w} x {h} px (rows count from the top)"));
            }
            if list.iter().any(|s| s.name == *n) {
                return Err(format!("two strips are called '{n}'"));
            }
            list.push(Strip { name: n.clone(), v0: 1.0 - y1 / h, v1: 1.0 - y0 / h, height: (y1 - y0) / h * size[1] });
        }
        name.clone_into(&mut material.name);
        share(&mut material);
        Ok(Self { name: name.into(), material, size, strips: list })
    }
}

fn share(m: &mut Material) {
    let mut maps = m.maps.as_deref().cloned().unwrap_or_default();
    maps.shared = true;
    m.maps = Some(Arc::new(maps));
    m.paint = None;
}

/// A part seen straight on: from the front, or from above when it lies flat.
struct Facing {
    up: Vec3,
    n: Vec3,
    /// Extent along x and up.
    low: [f64; 2],
    high: [f64; 2],
    /// Nearest and farthest surface along `n`.
    front: f64,
    depth: f64,
}

fn facing(m: &PolyMesh) -> Facing {
    let b = m.aabb();
    let s = b.size();
    if s.z < s.y * 0.999 {
        Facing { up: Vec3::Y, n: Vec3::Z, low: [b.min.x, b.min.y], high: [b.max.x, b.max.y], front: b.max.z, depth: s.z }
    } else {
        Facing { up: Vec3::Z, n: Vec3::new(0.0, -1.0, 0.0), low: [b.min.x, b.min.z], high: [b.max.x, b.max.z], front: -b.min.y, depth: s.y }
    }
}

/// How far a part must reach past the picture, so that its worn and shaded ends stay outside.
const OVERHANG: f64 = 1.02;

struct Window {
    f: Facing,
    low: [f64; 2],
    high: [f64; 2],
    uv: [f64; 4],
}

/// Bake each part onto its rectangle of one texture.
fn shoot(name: &str, parts: &[&PolyMesh], windows: &[Window], tile: [f64; 3], o: &BakeOptions, cutout: bool, cache: &mut MaskCache) -> Result<Material, String> {
    // Far enough apart not to shade one another.
    let step = windows.iter().map(|w| (w.f.high[0] - w.f.low[0]) + (w.f.high[1] - w.f.low[1]) + w.f.depth).fold(0.0, f64::fmax) * 2.0;
    let (mut sources, mut quads) = (Vec::new(), Vec::new());
    let mut cage = 0.0f64;
    for (k, (m, w)) in parts.iter().zip(windows).enumerate() {
        let shift = Vec3::new(0.0, 0.0, step * k as f64);
        let mut s = (*m).clone();
        s.verts.iter_mut().for_each(|v| *v += shift);
        sources.push(s);
        let at = |x: f64, y: f64| Vec3::X * x + w.f.up * y + w.f.n * (w.f.front + w.f.depth.fmax(1e-6) * 1e-3) + shift;
        let mut q = PolyMesh::new();
        let v = [at(w.low[0], w.low[1]), at(w.high[0], w.low[1]), at(w.high[0], w.high[1]), at(w.low[0], w.high[1])].map(|p| q.add_vert(p));
        q.add_face(v.to_vec(), 0, None);
        q.faces[0].uvs = [[w.uv[0], w.uv[1]], [w.uv[2], w.uv[1]], [w.uv[2], w.uv[3]], [w.uv[0], w.uv[3]]].map(|p| p.map(|x| x as f32)).into_iter().collect();
        quads.push(q);
        // The bake looks six cages deep.
        cage = cage.fmax(w.f.depth / 6.0 * 1.05);
    }
    let size = windows[0].high[0] - windows[0].low[0];
    let mut b = o.clone();
    name.clone_into(&mut b.name);
    b.uv = UvMode::Given;
    b.paired = true;
    b.tile = tile;
    b.cutout = cutout;
    b.cage = Some(o.cage.unwrap_or(cage.fmax(size * 1e-4)));
    let targets: Vec<&PolyMesh> = quads.iter().collect();
    let sources: Vec<&PolyMesh> = sources.iter().collect();
    let out = bake::bake(&targets, Some(&sources), &[], &[], &b, cache)?;
    if !cutout && out.report.misses > 0 {
        let share = out.report.misses as f64 * 100.0 / (out.report.misses + out.report.texels) as f64;
        if share > 0.05 {
            return Err(format!("{share:.1} % of the picture shows nothing: a part has gaps or does not fill its strip; put a plate behind it, or pass cutout=true to keep the gaps as holes"));
        }
    }
    let mut m = out.material;
    name.clone_into(&mut m.name);
    share(&mut m);
    Ok(m)
}

fn too_short(name: &str, way: &str, has: f64, size: f64) -> String {
    let f = crate::render::fmt_num;
    let r = |x: f64| (x * 1000.0).round() / 1000.0;
    format!("'{name}' is {} {way} and the sheet shows {}: make it longer (e.g. {}), so that its ends stay outside the picture", f(r(has)), f(size), f(r(size * 1.1)))
}

/// A trim sheet `size` long and high from `parts` (name, model). Each part is one strip, modelled at
/// real size along x and longer than the sheet; the first lies at the top. With `cutout` a shorter
/// one holds single pieces between x = 0 and `size`.
pub fn bake_trim(name: &str, parts: &[(String, &PolyMesh)], size: f64, o: &BakeOptions, cutout: bool, cache: &mut MaskCache) -> Result<Sheet, String> {
    if parts.is_empty() {
        return Err("a trim sheet needs at least one strip".into());
    }
    let side = o.resolution as f64;
    let pad = o.padding.unwrap_or((o.resolution / 256).max(2)) as f64;
    let px = side / size;
    let mut row = 0.0;
    let (mut windows, mut strips) = (Vec::new(), Vec::<Strip>::new());
    for (n, m) in parts {
        let plain = n.trim_start_matches('_').to_string();
        if strips.iter().any(|s| s.name == plain) {
            return Err(format!("two strips are called '{plain}'"));
        }
        let f = facing(m);
        let long = f.high[0] - f.low[0];
        // Single things with air round them (feathers, leaves): x = 0 is the left edge of the picture.
        let single = cutout && long < size * OVERHANG;
        if !single && long < size * OVERHANG {
            return Err(too_short(n, "long", long, size));
        }
        if single && (f.low[0] < -1e-6 * size || f.high[0] > size * (1.0 + 1e-6)) {
            let r = |x: f64| crate::render::fmt_num((x * 1000.0).round() / 1000.0);
            return Err(format!("'{n}' runs from x={} to {}: a strip of single pieces must lie between x=0 and size={}", r(f.low[0]), r(f.high[0]), r(size)));
        }
        let (mid, height) = (if single { size * 0.5 } else { (f.low[0] + f.high[0]) * 0.5 }, f.high[1] - f.low[1]);
        let top: f64 = row + pad;
        let (v1, v0) = (1.0 - top / side, 1.0 - (top + height * px) / side);
        row = (top + height * px + pad).ceil();
        windows.push(Window { low: [mid - size * 0.5, f.low[1]], high: [mid + size * 0.5, f.high[1]], uv: [0.0, v0, 1.0, v1], f });
        strips.push(Strip { name: plain, v0, v1, height });
    }
    if row > side + 0.5 {
        let need = row / side * size;
        return Err(format!(
            "the strips and the gaps between them are {need:.2} high and a sheet of size={size} holds {size}: raise size=, or put some strips on a second sheet",
        ));
    }
    let models: Vec<&PolyMesh> = parts.iter().map(|p| p.1).collect();
    let reach = o.ao_distance.unwrap_or(strips.iter().map(|s| s.height).fold(0.0, f64::fmax) * 0.15).fmin(size * 0.1);
    let b = BakeOptions { ao_distance: Some(reach), ..o.clone() };
    let material = shoot(name, &models, &windows, [size, 0.0, 0.0], &b, cutout, cache)?;
    Ok(Sheet { name: name.into(), material, size: [size, size], strips })
}

/// A square texture `size` wide from the middle of `part`, for a surface that repeats both ways.
pub fn bake_tile(name: &str, part: (&str, &PolyMesh), size: f64, o: &BakeOptions, cutout: bool, cache: &mut MaskCache) -> Result<Sheet, String> {
    let f = facing(part.1);
    for (k, way) in ["long", "high"].into_iter().enumerate() {
        if f.high[k] - f.low[k] < size * OVERHANG {
            return Err(too_short(part.0, way, f.high[k] - f.low[k], size));
        }
    }
    let mid = [(f.low[0] + f.high[0]) * 0.5, (f.low[1] + f.high[1]) * 0.5];
    let tile = Vec3::X * size + f.up * size;
    let w = Window { low: mid.map(|c| c - size * 0.5), high: mid.map(|c| c + size * 0.5), uv: [0.0, 0.0, 1.0, 1.0], f };
    let b = BakeOptions { ao_distance: Some(o.ao_distance.unwrap_or(size * 0.05)), ..o.clone() };
    let material = shoot(name, &[part.1], &[w], [tile.x, tile.y, tile.z], &b, cutout, cache)?;
    Ok(Sheet { name: name.into(), material, size: [size, size], strips: Vec::new() })
}

/// `sides` upright see-through pictures of `part`, crossed on its middle axis: what a tree or a bush
/// is from far away. Each picture is two triangles and all share one square texture, side by side.
pub fn bake_billboard(name: &str, part: &PolyMesh, sides: usize, o: &BakeOptions, cache: &mut MaskCache) -> Result<PolyMesh, String> {
    if part.faces.is_empty() {
        return Err("the part is empty".into());
    }
    let b = part.aabb();
    let middle = Vec3::new((b.min.x + b.max.x) * 0.5, (b.min.y + b.max.y) * 0.5, 0.0);
    let (pad, share) = (o.padding.unwrap_or((o.resolution / 256).max(2)) as f64 / o.resolution as f64, 1.0 / sides as f64);
    let turn = |k: usize| 180.0 * k as f64 * share;
    let (mut turned, mut windows) = (Vec::new(), Vec::new());
    for k in 0..sides {
        let mut m = part.clone();
        m.translate_object(-middle);
        m.rotate_object_deg(0.0, 0.0, -turn(k));
        let b = m.aabb();
        let (low, high) = ([b.min.x, b.min.z], [b.max.x, b.max.z]);
        if high[0] - low[0] <= 0.0 || high[1] - low[1] <= 0.0 {
            return Err("the part is flat and has no height or width to photograph".into());
        }
        let f = Facing { up: Vec3::Z, n: Vec3::new(0.0, -1.0, 0.0), low, high, front: -b.min.y, depth: b.size().y };
        let u = k as f64 * share;
        windows.push(Window { low, high, uv: [u + pad, pad, u + share - pad, 1.0 - pad], f });
        turned.push(m);
    }
    let parts: Vec<&PolyMesh> = turned.iter().collect();
    let mut material = shoot(name, &parts, &windows, [0.0; 3], o, true, cache)?;
    material.double_sided = true;
    // Relief needs the light of the picture's own plane, and these sheets are lit as a crown is.
    if let Some(maps) = material.maps.as_mut().map(Arc::make_mut) {
        maps.normal = None;
    }
    let mut out = PolyMesh::new();
    out.materials = vec![material];
    for (k, w) in windows.iter().enumerate() {
        let mut q = PolyMesh::new();
        let v = [(w.low[0], w.low[1]), (w.high[0], w.low[1]), (w.high[0], w.high[1]), (w.low[0], w.high[1])].map(|(x, z)| q.add_vert(Vec3::new(x, 0.0, z)));
        q.rotate_deg(0.0, 0.0, turn(k));
        let v = v.map(|i| out.add_vert(q.verts[i] + middle));
        out.add_face(v.to_vec(), 0, None);
        let last = out.faces.len() - 1;
        out.faces[last].uvs = [[w.uv[0], w.uv[1]], [w.uv[2], w.uv[1]], [w.uv[2], w.uv[3]], [w.uv[0], w.uv[3]]].map(|p| p.map(|x| x as f32)).into_iter().collect();
    }
    out.origin = part.origin;
    out.surface = true;
    // Lit from above and from its side, as the round plant is, whichever sheet one looks at.
    let normals: Vec<Vec<Vec3>> = out.faces.iter().map(|f| f.verts.iter().map(|&v| {
        let d = out.verts[v] - middle;
        (Vec3::new(d.x, d.y, 0.0).normalized() * 0.6 + Vec3::Z).normalized()
    }).collect()).collect();
    crate::marks::set_custom_normals(&mut out, &normals);
    Ok(out)
}

/// Put UVs back on the faces of `low`, a simplified `high`, that wear a sheet (`all`: on every
/// face): every corner reads the picture where it lies on the original.
pub fn carry_uvs(low: &mut PolyMesh, high: &PolyMesh, all: bool) {
    let wears = |m: &PolyMesh, f: usize| all || m.materials.get(m.faces[f].mat_id as usize).is_some_and(bake::is_kept);
    if !all && low.materials.iter().all(|m| !bake::is_kept(m)) {
        return;
    }
    // One surface per material, so that a face finds its own even where two lie together.
    let count = low.materials.len();
    let tri = high.triangulated();
    let mut own: Vec<Option<(crate::bvh::TriBvh, Vec<usize>, PolyMesh)>> = (0..count).map(|_| None).collect();
    for (id, slot) in own.iter_mut().enumerate() {
        let list: Vec<usize> = (0..tri.faces.len()).filter(|&f| tri.faces[f].mat_id as usize == id && wears(&tri, f) && tri.faces[f].uvs.len() == 3).collect();
        if !list.is_empty() {
            let mut m = PolyMesh::new();
            m.verts = tri.verts.clone();
            m.faces = list.iter().map(|&f| tri.faces[f].clone()).collect();
            *slot = Some((crate::bvh::TriBvh::build(&m), list, m));
        }
    }
    // The picture's place on triangle `f` of `m`, at a point near it.
    let read = |m: &PolyMesh, f: usize, p: Vec3| -> [f64; 2] {
        let t = &m.faces[f];
        let [a, b, c] = [0, 1, 2].map(|i| m.verts[t.verts[i]]);
        let (e1, e2, d) = (b - a, c - a, p - a);
        let (d00, d01, d11, d20, d21) = (e1.len_sq(), e1.dot(e2), e2.len_sq(), d.dot(e1), d.dot(e2));
        let det = d00 * d11 - d01 * d01;
        if det <= d00 * d11 * 1e-12 {
            return t.uvs[0].map(f64::from);
        }
        let (v, w) = ((d11 * d20 - d01 * d21) / det, (d00 * d21 - d01 * d20) / det);
        [0, 1].map(|k| t.uvs[0][k] as f64 * (1.0 - v - w) + t.uvs[1][k] as f64 * v + t.uvs[2][k] as f64 * w)
    };
    let uvs = bake::parallel(low.faces.len(), |f| {
        let (bvh, _, m) = own.get(low.faces[f].mat_id as usize)?.as_ref()?;
        let c = low.face_centroid(f);
        let home = bvh.closest_point(c)?.face_idx;
        let whole: Vec<[f64; 2]> = low.faces[f].verts.iter().map(|&v| read(m, home, low.verts[v])).collect();
        let each: Vec<[f64; 2]> = low.faces[f].verts.iter().map(|&v| {
            // Just inside the face, to stay on this side of a seam.
            let p = low.verts[v] + (c - low.verts[v]) * 0.02;
            bvh.closest_point(p).map_or([f64::NAN; 2], |h| read(m, h.face_idx, low.verts[v]))
        }).collect();
        // Across a seam the corners would disagree: then the middle of the face decides for all.
        let span = |u: &[[f64; 2]]| (0..u.len()).map(|i| (u[i], u[(i + 1) % u.len()])).map(|(a, b)| (a[0] - b[0]).fhypot(a[1] - b[1])).fold(0.0, f64::fmax);
        let pick = if span(&each) <= span(&whole) * 1.5 + 1e-9 { each } else { whole };
        Some(pick.into_iter().map(|p| p.map(|x| x as f32)).collect::<Vec<_>>())
    });
    for (f, uv) in low.faces.iter_mut().zip(uvs) {
        if let Some(uv) = uv {
            f.uvs = uv;
        }
    }
}
