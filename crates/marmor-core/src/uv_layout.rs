//! UV layout export (parity backlog U3): Blender's "Export UV Layout" as `.svg`, `.png` or `.eps`.
//!
//! Selected by file name: `part.uv.svg` / `part.uv.png` / `part.uv.eps`. Blender's options go in
//! dash-separated tokens after `.uv`: a size `WxH` (or `N` for a square; default 1024) and a fill
//! opacity `oF` (0..1, default 0.25), e.g. `part.uv-2048x1024-o0.5.png`. The layout of the active
//! UV map is drawn in the unit square, V up: each face filled with grey at that opacity, its
//! edges on top, on a transparent background for `.png`. With several parts (scene export) all
//! layouts are overlaid. Every face is drawn (Blender's `export_all`; a script has no edit-mode
//! selection) and the part is already evaluated (Blender's `modified`). Blender's Export Tiles:
//! the token `udim` writes one file per UDIM tile the UVs reach (`part.uv-udim.1001.png`,
//! `.1002`, ...: 1001 + u tile + 10 x v tile), `uvtile` one per tile named `.u1_v1`, `.u2_v1`, ...;
//! each file draws the layout moved so that its tile is the unit square.

use crate::fmath::Fmath;
use crate::mesh::PolyMesh;

/// Blender's Export Tiles: only the 0..1 tile, or one file per tile in the UDIM or UVTILE scheme.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LayoutTiles {
    #[default]
    None,
    Udim,
    UvTile,
}

/// Blender's `export_layout` options read from the file name.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutOptions {
    pub width: usize,
    pub height: usize,
    pub opacity: f64,
    pub tiles: LayoutTiles,
}

impl Default for LayoutOptions {
    fn default() -> Self {
        Self { width: 1024, height: 1024, opacity: 0.25, tiles: LayoutTiles::None }
    }
}

/// `(kind, options)` of a UV layout path: `name.uv[-WxH][-oF][-udim|-uvtile].(svg|png|eps)`.
pub fn layout_spec(path: &std::path::Path) -> Option<(&'static str, Result<LayoutOptions, String>)> {
    let name = path.file_name()?.to_str()?.to_ascii_lowercase();
    let (stem, kind) = if let Some(s) = name.strip_suffix(".svg") {
        (s, "svg")
    } else if let Some(s) = name.strip_suffix(".png") {
        (s, "png")
    } else {
        (name.strip_suffix(".eps")?, "eps")
    };
    if stem.ends_with(".uv") {
        return Some((kind, Ok(LayoutOptions::default())));
    }
    let at = stem.rfind(".uv-")?;
    let mut o = LayoutOptions::default();
    for tok in stem[at + 4..].split('-') {
        let bad = format!("UV layout name token '{tok}': use WxH (or N, 16..8192) for the size, oF (0..1) for the fill opacity and udim or uvtile for one file per tile, e.g. part.uv-2048x1024-o0.5.png");
        match tok {
            "udim" => {
                o.tiles = LayoutTiles::Udim;
                continue;
            }
            "uvtile" => {
                o.tiles = LayoutTiles::UvTile;
                continue;
            }
            _ => {}
        }
        if let Some(f) = tok.strip_prefix('o') {
            match f.parse::<f64>() {
                Ok(v) if (0.0..=1.0).contains(&v) => o.opacity = v,
                _ => return Some((kind, Err(bad))),
            }
            continue;
        }
        let dims: Vec<Option<usize>> = tok.split('x').map(|t| t.parse().ok()).collect();
        match dims.as_slice() {
            [Some(w)] if (16..=8192).contains(w) => (o.width, o.height) = (*w, *w),
            [Some(w), Some(h)] if (16..=8192).contains(w) && (16..=8192).contains(h) => (o.width, o.height) = (*w, *h),
            _ => return Some((kind, Err(bad))),
        }
    }
    Some((kind, Ok(o)))
}

/// True for UV layout paths (`*.uv.svg`, `*.uv.png`, `*.uv.eps`, with optional option tokens).
pub fn is_layout_path(path: &std::path::Path) -> bool {
    layout_kind(path).is_some()
}

/// `Some("svg" | "png" | "eps")` for UV layout paths.
pub fn layout_kind(path: &std::path::Path) -> Option<&'static str> {
    layout_spec(path).map(|(k, _)| k)
}

fn faces_with_uvs<'a>(parts: &'a [(&'a str, &'a PolyMesh)]) -> impl Iterator<Item = &'a [[f32; 2]]> + 'a {
    parts
        .iter()
        .flat_map(|(_, m)| m.faces.iter())
        .filter(|f| f.uvs.len() == f.verts.len() && f.uvs.len() >= 3)
        .map(|f| f.uvs.as_slice())
}

fn check(parts: &[(&str, &PolyMesh)]) -> Result<(), String> {
    if faces_with_uvs(parts).next().is_none() {
        return Err("UV layout: no face has UVs (unwrap or project first)".into());
    }
    Ok(())
}

/// SVG of the UV layout, `size` pixels square.
pub fn layout_svg(parts: &[(&str, &PolyMesh)], size: usize) -> Result<String, String> {
    layout_svg_opts(parts, &LayoutOptions { width: size, height: size, ..Default::default() })
}

/// SVG of the UV layout with Blender's size and fill opacity.
pub fn layout_svg_opts(parts: &[(&str, &PolyMesh)], o: &LayoutOptions) -> Result<String, String> {
    layout_svg_tile(parts, o, (0, 0))
}

/// The SVG of UV tile `tile` (its corner at `tile` in UV space).
fn layout_svg_tile(parts: &[(&str, &PolyMesh)], o: &LayoutOptions, tile: (i64, i64)) -> Result<String, String> {
    check(parts)?;
    let (tu, tv) = (tile.0 as f64, tile.1 as f64);
    let (w, h) = (o.width.max(16), o.height.max(16));
    let (sw, sh) = (w as f64, h as f64);
    let mut out = String::new();
    out.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\">\n<rect x=\"0\" y=\"0\" width=\"{w}\" height=\"{h}\" fill=\"none\" stroke=\"#888888\" stroke-width=\"1\"/>\n"
    ));
    for (name, m) in parts {
        out.push_str(&format!(
            "<g id=\"{}\" fill=\"#808080\" fill-opacity=\"{}\" stroke=\"#000000\" stroke-width=\"1\" stroke-linejoin=\"round\">\n",
            xml_id(name),
            o.opacity
        ));
        for f in &m.faces {
            if f.uvs.len() != f.verts.len() || f.uvs.len() < 3 {
                continue;
            }
            let pts: Vec<String> = f.uvs.iter().map(|uv| format!("{:.2},{:.2}", (uv[0] as f64 - tu) * sw, (1.0 - uv[1] as f64 + tv) * sh)).collect();
            out.push_str(&format!("<polygon points=\"{}\"/>\n", pts.join(" ")));
        }
        out.push_str("</g>\n");
    }
    out.push_str("</svg>\n");
    Ok(out)
}

fn xml_id(s: &str) -> String {
    let t: String = s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect();
    if t.is_empty() { "part".into() } else { t }
}

/// EPS of the UV layout (Blender's `mode="EPS"`): grey fills at the opacity's grey level (EPS
/// has no transparency), black edges.
pub fn layout_eps(parts: &[(&str, &PolyMesh)], o: &LayoutOptions) -> Result<String, String> {
    layout_eps_tile(parts, o, (0, 0))
}

fn layout_eps_tile(parts: &[(&str, &PolyMesh)], o: &LayoutOptions, tile: (i64, i64)) -> Result<String, String> {
    check(parts)?;
    let (tu, tv) = (tile.0 as f64, tile.1 as f64);
    let (w, h) = (o.width.max(16), o.height.max(16));
    let grey = 1.0 - 0.5 * o.opacity;
    let mut out = format!("%!PS-Adobe-3.0 EPSF-3.0\n%%Creator: Marmor\n%%BoundingBox: 0 0 {w} {h}\n%%EndComments\n1 setlinejoin 1 setlinewidth\n");
    for f in faces_with_uvs(parts) {
        let mut path = String::new();
        for (i, uv) in f.iter().enumerate() {
            path.push_str(&format!("{:.2} {:.2} {}\n", (uv[0] as f64 - tu) * w as f64, (uv[1] as f64 - tv) * h as f64, if i == 0 { "moveto" } else { "lineto" }));
        }
        out.push_str(&format!("newpath\n{path}closepath gsave {grey:.3} setgray fill grestore 0 setgray stroke\n"));
    }
    out.push_str("showpage\n%%EOF\n");
    Ok(out)
}

/// RGBA raster of the layout (`size` x `size`, top row first).
pub fn layout_rgba(parts: &[(&str, &PolyMesh)], size: usize) -> Result<Vec<u8>, String> {
    let n = size.clamp(16, 8192);
    layout_rgba_opts(parts, &LayoutOptions { width: n, height: n, ..Default::default() })
}

/// RGBA raster of the layout (`width` x `height`, top row first).
pub fn layout_rgba_opts(parts: &[(&str, &PolyMesh)], o: &LayoutOptions) -> Result<Vec<u8>, String> {
    layout_rgba_tile(parts, o, (0, 0))
}

fn layout_rgba_tile(parts: &[(&str, &PolyMesh)], o: &LayoutOptions, tile: (i64, i64)) -> Result<Vec<u8>, String> {
    check(parts)?;
    let (n, hh) = (o.width.clamp(16, 8192), o.height.clamp(16, 8192));
    let mut px = vec![0u8; n * hh * 4];
    let (tu, tv) = (tile.0 as f64, tile.1 as f64);
    let to_px = |uv: [f32; 2]| -> [f64; 2] { [(uv[0] as f64 - tu) * n as f64, (1.0 - uv[1] as f64 + tv) * hh as f64] };
    let blend = |px: &mut [u8], x: usize, y: usize, c: [u8; 3], a: f64| {
        let i = (y * n + x) * 4;
        let da = px[i + 3] as f64 / 255.0;
        let oa = a + da * (1.0 - a);
        if oa <= 0.0 {
            return;
        }
        for k in 0..3 {
            let v = (c[k] as f64 * a + px[i + k] as f64 * da * (1.0 - a)) / oa;
            px[i + k] = v.round().clamp(0.0, 255.0) as u8;
        }
        px[i + 3] = (oa * 255.0).round() as u8;
    };
    // Fills: scanline per face polygon (even-odd), alpha 0.25.
    for uvs in faces_with_uvs(parts) {
        let poly: Vec<[f64; 2]> = uvs.iter().map(|&u| to_px(u)).collect();
        let y0 = poly.iter().map(|p| p[1]).fold(f64::INFINITY, f64::fmin).floor().fmax(0.0) as usize;
        let y1 = (poly.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::fmax).ceil() as usize).min(hh);
        for y in y0..y1 {
            let yc = y as f64 + 0.5;
            let mut xs: Vec<f64> = Vec::new();
            for i in 0..poly.len() {
                let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
                if (a[1] <= yc) != (b[1] <= yc) {
                    xs.push(a[0] + (yc - a[1]) / (b[1] - a[1]) * (b[0] - a[0]));
                }
            }
            xs.sort_by(|a, b| a.total_cmp(b));
            for pair in xs.chunks(2) {
                if pair.len() < 2 {
                    continue;
                }
                let xa = (pair[0] - 0.5).ceil().fmax(0.0) as usize;
                let xb = ((pair[1] - 0.5).floor() as isize).min(n as isize - 1);
                if xb < 0 {
                    continue;
                }
                for x in xa..=(xb as usize) {
                    blend(&mut px, x, y, [128, 128, 128], o.opacity);
                }
            }
        }
    }
    // Edges: 1 px lines.
    for uvs in faces_with_uvs(parts) {
        for i in 0..uvs.len() {
            let (a, b) = (to_px(uvs[i]), to_px(uvs[(i + 1) % uvs.len()]));
            let steps = ((b[0] - a[0]).abs().fmax((b[1] - a[1]).abs()).ceil() as usize).max(1);
            for k in 0..=steps {
                let t = k as f64 / steps as f64;
                let x = (a[0] + (b[0] - a[0]) * t).floor();
                let y = (a[1] + (b[1] - a[1]) * t).floor();
                if x >= 0.0 && y >= 0.0 && (x as usize) < n && (y as usize) < hh {
                    blend(&mut px, x as usize, y as usize, [0, 0, 0], 1.0);
                }
            }
        }
    }
    Ok(px)
}

/// PNG bytes of the layout.
pub fn layout_png(parts: &[(&str, &PolyMesh)], size: usize) -> Result<Vec<u8>, String> {
    let n = size.clamp(16, 8192);
    let rgba = layout_rgba(parts, n)?;
    Ok(crate::render::encode_png_rgba(n as u32, n as u32, &rgba))
}

/// Write the layout to `path` (`*.uv.svg`, `*.uv.png` or `*.uv.eps`, options in the name).
pub fn write_layout(parts: &[(&str, &PolyMesh)], path: &std::path::Path) -> Result<usize, String> {
    let Some((kind, o)) = layout_spec(path) else {
        return Err(format!("{}: not a UV layout path (use *.uv.svg, *.uv.png or *.uv.eps)", path.display()));
    };
    let o = o?;
    let draw = |tile: (i64, i64)| -> Result<Vec<u8>, String> {
        Ok(match kind {
            "svg" => layout_svg_tile(parts, &o, tile)?.into_bytes(),
            "eps" => layout_eps_tile(parts, &o, tile)?.into_bytes(),
            _ => {
                let rgba = layout_rgba_tile(parts, &o, tile)?;
                crate::render::encode_png_rgba(o.width as u32, o.height as u32, &rgba)
            }
        })
    };
    if o.tiles == LayoutTiles::None {
        let bytes = draw((0, 0))?;
        std::fs::write(path, &bytes).map_err(|e| format!("create {}: {e}", path.display()))?;
        return Ok(bytes.len());
    }
    check(parts)?;
    let tiles = tiles_to_export(parts);
    if tiles.is_empty() {
        return Err("UV layout: no UVs in a tile at u, v >= 0 (Export Tiles writes the tiles from 0, 0 up)".into());
    }
    let mut total = 0;
    for tile in tiles {
        let p = tile_path(path, kind, o.tiles, tile);
        let bytes = draw(tile)?;
        std::fs::write(&p, &bytes).map_err(|e| format!("create {}: {e}", p.display()))?;
        total += bytes.len();
    }
    Ok(total)
}

/// Blender's `tiles_to_export`: the tiles holding a UV corner, sorted; a corner exactly on a tile's
/// right or upper edge (within 1e-6) counts for that tile, not the next, and tiles below 0 are
/// left out.
pub fn tiles_to_export(parts: &[(&str, &PolyMesh)]) -> Vec<(i64, i64)> {
    let mut tiles: std::collections::BTreeSet<(i64, i64)> = std::collections::BTreeSet::new();
    for uvs in faces_with_uvs(parts) {
        for uv in uvs {
            let (u, v) = (f64::from(uv[0]), f64::from(uv[1]));
            let (mut x, mut y) = (u.floor() as i64, v.floor() as i64);
            if x > 0 && u < x as f64 + 1e-6 {
                x -= 1;
            }
            if y > 0 && v < y as f64 + 1e-6 {
                y -= 1;
            }
            if x >= 0 && y >= 0 {
                tiles.insert((x, y));
            }
        }
    }
    tiles.into_iter().collect()
}

/// `name.uv-udim.png` -> `name.uv-udim.1001.png` (UDIM 1001 + u + 10 v) or `name.uv-uvtile.u1_v1.png`.
fn tile_path(path: &std::path::Path, kind: &str, tiles: LayoutTiles, tile: (i64, i64)) -> std::path::PathBuf {
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("layout.uv");
    let stem = &name[..name.len().saturating_sub(kind.len() + 1)];
    let tag = match tiles {
        LayoutTiles::Udim => format!("{:04}", 1001 + tile.0 + tile.1 * 10),
        _ => format!("u{}_v{}", tile.0 + 1, tile.1 + 1),
    };
    path.with_file_name(format!("{stem}.{tag}.{}", &name[name.len().saturating_sub(kind.len())..]))
}

/// Layout of one scene part (`part`, else the part `export` would write) or, with `all`, of
/// every named part overlaid. Returns the bytes written.
pub fn write_scene_layout(scene: &crate::scene::Scene, path: &std::path::Path, part: Option<&str>, all: bool) -> Result<usize, String> {
    if all {
        let names = scene.part_names();
        let meshes: Vec<(String, std::sync::Arc<PolyMesh>)> =
            names.into_iter().filter_map(|n| scene.get_part(&n).ok().map(|m| (n.clone(), std::sync::Arc::clone(m)))).collect();
        let refs: Vec<(&str, &PolyMesh)> = meshes.iter().map(|(n, m)| (n.as_str(), m.as_ref())).collect();
        write_layout(&refs, path)
    } else {
        let mesh = scene.merged_mesh(part).map_err(|e| e.to_string())?;
        write_layout(&[(part.unwrap_or("part"), &mesh)], path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_svg_and_png_of_an_unwrapped_box() {
        let mut m = crate::primitives::make_box(1.0, 1.0, 1.0, 0);
        assert!(layout_svg(&[("b", &m)], 256).is_err(), "no UVs yet");
        crate::uv::unwrap_lscm(&mut m, 45.0, 0.01).unwrap();
        let svg = layout_svg(&[("b", &m)], 256).unwrap();
        assert_eq!(svg.matches("<polygon").count(), m.faces.len());
        let rgba = layout_rgba(&[("b", &m)], 64).unwrap();
        let covered = rgba.chunks(4).filter(|p| p[3] > 0).count();
        assert!(covered > 64 * 64 / 4, "covered {covered}");
        assert!(is_layout_path(std::path::Path::new("x/part.UV.png")) && !is_layout_path(std::path::Path::new("part.png")));
    }
}
