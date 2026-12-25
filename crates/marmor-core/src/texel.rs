//! Texel density: how many texture pixels cover a length of the surface, how evenly they are
//! spread, and from what distance the surface looks sharp in a first-person view.

use crate::fmath::Fmath;
use crate::mesh::{Material, PolyMesh};

/// Screen the "sharp from" distance is worked out for: 1080 lines, 60 degrees from top to bottom
/// (a 16:9 screen with the usual 90 degrees from side to side).
pub const SCREEN_LINES: f64 = 1080.0;
pub const SCREEN_FOV_DEG: f64 = 60.0;
/// Texture size assumed for a surface without an image.
pub const ASSUMED_SIDE: usize = 2048;

/// Screen pixels that cover one unit of length seen from one unit away.
pub fn pixels_at_unit_distance(lines: f64, fov_deg: f64) -> f64 {
    lines * 0.5 / (fov_deg.to_radians() * 0.5).ftan()
}

/// Closest distance (in the unit of `density`) at which no texture pixel is larger than a screen pixel.
pub fn sharp_from(density: f64) -> f64 {
    pixels_at_unit_distance(SCREEN_LINES, SCREEN_FOV_DEG) / density.fmax(1e-12)
}

/// Pixel size of the image that decides how sharp a material looks: its colour, else its largest.
pub fn image_size(m: &Material) -> Option<(usize, usize)> {
    let maps = m.maps.as_ref()?;
    maps.base_color.as_ref().and_then(|t| t.size()).or_else(|| maps.textures().filter_map(|t| t.size()).max_by_key(|s| s.0 * s.1))
}

/// Corner UVs of a face in image pixels (after the material's UV transform), or `None` without UVs.
pub fn corner_texels(mesh: &PolyMesh, fi: usize, assumed: usize) -> Option<Vec<[f64; 2]>> {
    let f = &mesh.faces[fi];
    if f.uvs.len() != f.verts.len() {
        return None;
    }
    let mat = mesh.materials.get(f.mat_id as usize);
    let (w, h) = mat.and_then(image_size).unwrap_or((assumed, assumed));
    let xf = mat.and_then(|m| m.maps.as_ref()).map(|m| m.uv).unwrap_or_default();
    Some(f.uvs.iter().map(|&uv| { let t = xf.apply(uv); [t[0] as f64 * w as f64, t[1] as f64 * h as f64] }).collect())
}

/// Texture pixels per model unit on one face, and how far the picture is stretched on it (1: not).
#[derive(Debug, Clone, Copy)]
pub struct FaceTexels {
    pub density: f64,
    pub stretch: f64,
    pub area: f64,
}

pub fn face_texels(mesh: &PolyMesh, fi: usize, assumed: usize) -> Option<FaceTexels> {
    let t = corner_texels(mesh, fi, assumed)?;
    let f = &mesh.faces[fi];
    let n = mesh.face_normal(fi);
    // First fundamental form of position over the image, summed over a fan (exact for flat faces).
    let (mut e, mut g, mut m, mut a3, mut a2) = (0.0, 0.0, 0.0, 0.0, 0.0);
    let p0 = mesh.verts[f.verts[0]];
    for k in 1..f.verts.len().saturating_sub(1) {
        let (d1, d2) = (mesh.verts[f.verts[k]] - p0, mesh.verts[f.verts[k + 1]] - p0);
        let (u1, u2) = ([t[k][0] - t[0][0], t[k][1] - t[0][1]], [t[k + 1][0] - t[0][0], t[k + 1][1] - t[0][1]]);
        let area = 0.5 * d1.cross(d2).dot(n);
        let det = u1[0] * u2[1] - u2[0] * u1[1];
        a3 += area;
        a2 += 0.5 * det;
        if det.abs() < 1e-12 {
            continue;
        }
        let du = (d1 * u2[1] - d2 * u1[1]) * (1.0 / det);
        let dv = (d2 * u1[0] - d1 * u2[0]) * (1.0 / det);
        let w = area.abs();
        e += w * du.len_sq();
        g += w * dv.len_sq();
        m += w * du.dot(dv);
    }
    if a3.abs() <= 1e-300 {
        return None;
    }
    let half = (e + g) * 0.5;
    let r = ((e - g) * 0.5).fhypot(m);
    let stretch = if half - r > 1e-300 * half.fmax(1.0) && half > 0.0 { ((half + r) / (half - r).fmax(half * 1e-12)).sqrt() } else { f64::INFINITY };
    Some(FaceTexels { density: (a2.abs() / a3.abs()).sqrt(), stretch, area: a3.abs() })
}

/// Density over a set of faces.
#[derive(Debug, Clone, Default)]
pub struct Density {
    /// Texture pixels per model unit: the values a tenth, half and nine tenths of the surface stay under.
    pub low: f64,
    pub median: f64,
    pub high: f64,
    /// Share of the surface where the picture is stretched more than 2 to 1.
    pub stretched: f64,
    /// Share of the surface without UVs.
    pub bare: f64,
    pub area: f64,
    /// No image was found on (some of) the surface, so [`ASSUMED_SIDE`] or the given size was used.
    pub assumed: bool,
}

/// Measure `faces` (all when `None`) of `mesh`; `None` when nothing has UVs.
pub fn measure<'a>(parts: impl IntoIterator<Item = (&'a PolyMesh, Option<&'a [usize]>)>, assumed: usize) -> Option<Density> {
    let (mut all, mut bare, mut stretched, mut guess) = (Vec::new(), 0.0, 0.0, false);
    for (mesh, faces) in parts {
        let every: Vec<usize>;
        let list = if let Some(f) = faces { f } else { every = (0..mesh.faces.len()).collect(); &every };
        for &fi in list {
            match face_texels(mesh, fi, assumed) {
                Some(t) if t.density > 0.0 => {
                    all.push((t.density, t.area));
                    stretched += if t.stretch > 2.0 { t.area } else { 0.0 };
                    guess |= mesh.materials.get(mesh.faces[fi].mat_id as usize).and_then(image_size).is_none();
                }
                _ => bare += mesh.face_area(fi),
            }
        }
    }
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let area: f64 = all.iter().map(|a| a.1).sum();
    if area <= 0.0 {
        return None;
    }
    let at = |q: f64| {
        let mut run = 0.0;
        all.iter().find(|a| { run += a.1; run >= q * area }).or(all.last()).map_or(0.0, |a| a.0)
    };
    Some(Density { low: at(0.1), median: at(0.5), high: at(0.9), stretched: stretched / area, bare: bare / (area + bare), area: area + bare, assumed: guess })
}

/// Scale every UV island among `faces` about its middle until it has `want` texture pixels per model
/// unit. Returns the islands and their median density before.
pub fn set_density(mesh: &mut PolyMesh, faces: Option<&[usize]>, want: f64, assumed: usize) -> Result<(usize, f64), String> {
    let chosen: Option<std::collections::HashSet<usize>> = faces.map(|f| f.iter().copied().collect());
    let before = measure([(&*mesh, faces)], assumed).ok_or("these faces have no UVs yet; add unwrap(), uv_project() or uv_tile() first")?;
    let mut n = 0;
    for isl in crate::marks::uv_islands(mesh) {
        let list: Vec<usize> = isl.into_iter().filter(|f| chosen.as_ref().is_none_or(|c| c.contains(f)) && mesh.faces[*f].uvs.len() == mesh.faces[*f].verts.len()).collect();
        let Some(d) = measure([(&*mesh, Some(&list[..]))], assumed) else { continue };
        let k = want / d.median;
        let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
        for uv in list.iter().flat_map(|&f| &mesh.faces[f].uvs) {
            (0..2).for_each(|i| (lo[i], hi[i]) = (lo[i].fmin(uv[i]), hi[i].fmax(uv[i])));
        }
        let mid = [0, 1].map(|i| (lo[i] + hi[i]) as f64 * 0.5);
        for &f in &list {
            for uv in &mut mesh.faces[f].uvs {
                *uv = [0, 1].map(|i| (mid[i] + (uv[i] as f64 - mid[i]) * k) as f32);
            }
        }
        n += 1;
    }
    Ok((n, before.median))
}

/// One line on a density for reports, in pixels per metre; `metres`: length of a model unit.
pub fn describe(d: &Density, metres: f64) -> String {
    let per_m = |v: f64| crate::render::fmt_num((v / metres).round());
    let near = sharp_from(d.median / metres);
    let near = if near < 0.1 { format!("{:.0} cm", near * 100.0) } else { format!("{near:.1} m") };
    let mut s = format!("{} px per m (from {} to {}), looks sharp from {near} away (1080p, 60 deg)", per_m(d.median), per_m(d.low), per_m(d.high));
    if d.stretched > 0.02 {
        s.push_str(&format!(", stretched on {:.0} %", d.stretched * 100.0));
    }
    if d.bare > 0.005 {
        s.push_str(&format!(", {:.0} % has no UVs", (d.bare * 100.0).fmax(1.0)));
    }
    s
}

/// Colour of a density relative to the wanted one: red a quarter or less (blurred), orange half,
/// green as wanted, blue twice, violet four times or more (wasted).
pub fn heat(ratio: f64) -> [f32; 3] {
    const STOPS: [[f32; 3]; 5] = [[0.86, 0.16, 0.13], [0.97, 0.58, 0.13], [0.24, 0.70, 0.33], [0.16, 0.58, 0.88], [0.42, 0.27, 0.78]];
    let x = (ratio.fmax(1e-9).fln() / std::f64::consts::LN_2 + 2.0).clamp(0.0, 4.0);
    let i = (x as usize).min(3);
    let t = (x - i as f64) as f32;
    std::array::from_fn(|k| STOPS[i][k] * (1.0 - t) + STOPS[i + 1][k] * t)
}
