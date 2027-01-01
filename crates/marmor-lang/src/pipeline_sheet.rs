//! Marmor-Pipe bindings for shared textures at a real size: `tile_sheet` and `trim_sheet` make
//! them, `uv_tile`, `uv_trim` and `uv_fit` lay surfaces on them, `texel_density` measures and sets
//! how sharp a surface is. Engine code lives in `marmor_core::{sheet, uv_lay, texel}`.

use super::paint_ops::{bake_options, flag, length, num, text, Kw};
use super::{check_allowed_kwargs, check_positional_count, material_from, Parser, Val};
use marmor_core::fmath::Fmath;
use marmor_core::feathers::{Cards, Cell, Feather, Key, Row};
use marmor_core::math::Vec3;
use marmor_core::render::fmt_num;
use marmor_core::selector::FaceSelector;
use marmor_core::sheet::{self, Sheet};
use marmor_core::texel;
use marmor_core::uv_lay::{self, Along, Chart, Fit, StripOptions, Wrap};
use marmor_core::PolyMesh;
use std::sync::Arc;

pub(super) const OPS: &[&str] = &["uv_tile", "uv_trim", "uv_fit", "texel_density"];
pub(super) const CALLS: &[&str] = &["tile_sheet", "trim_sheet", "texel_density", "feather", "feather_row"];

const BAKED: &[&str] = &["size", "resolution", "padding", "samples", "ao_rays", "ao_distance", "maps", "cage", "cutout", "part", "parts"];
const IMAGES: &[&str] = &[
    "size", "strips", "color", "metallic", "roughness", "emissive", "emissive_strength", "color_map", "opacity_map", "metallic_map", "roughness_map", "ao_map", "orm_map", "normal_map",
    "normal_format", "normal_strength", "ao_strength", "emissive_map", "alpha_mode", "alpha_cutoff", "clearcoat", "clearcoat_roughness", "clearcoat_map", "double_sided",
];

pub(super) fn allowed_kwargs(op: &str) -> Option<&'static [&'static str]> {
    Some(match op {
        "uv_tile" => &["sheet", "size", "faces", "scale", "turn", "offset", "up", "wrap", "angle", "tint"],
        "uv_trim" => &["sheet", "strip", "faces", "along", "flip", "real", "offset", "up", "wrap", "angle", "tint"],
        "uv_fit" => &["faces", "px", "region", "fit", "turn", "flip", "up", "group", "image", "wrap", "angle"],
        "texel_density" => &["faces", "texture"],
        _ => return None,
    })
}

pub(super) fn max_positional(op: &str) -> Option<usize> {
    Some(match op {
        "uv_tile" | "uv_fit" | "texel_density" => 1,
        "uv_trim" => 2,
        _ => return None,
    })
}

pub(super) fn usage(op: &str) -> Option<&'static str> {
    Some(match op {
        "tile_sheet" => "tile_sheet(\"concrete\", \"_part\", size=4, resolution=2048) or tile_sheet(\"brick\", color_map=\"brick.png\", normal_map=, size=2)",
        "trim_sheet" => "trim_sheet(\"metal\", [\"_panel\", \"_rivets\"], size=4, resolution=2048, cutout=false) or trim_sheet(\"metal\", color_map=\"m.png\", strips=[(\"rail\", 0, 128), ...pixel rows from the top], size=2)",
        "feather" => "feather(length, (front, rear) width, tip=0.5, quill=0.12, down=0.12, barbs=110, lean=1, splits=3, bend=0, shaft=, seed=0)",
        "feather_row" => "feather_row([(x,y,z, dx,dy,dz, length, width), ...from the body to the tip of the wing], count, sheet=\"feathers\", strip=\"name\" | (\"name\", u0, u1) | [several, in turn], under=, up=(0,0,1), cup=0.08, droop=0.03, roll=0, stack=0, segs=(5,2), taper=(0.5,1), vary=0.03, bones=[...], seed=0)",
        "uv_tile" => "uv_tile(\"sheet\" | size=units per repeat, faces=, scale=1, turn=0, offset=(0,0), up=, wrap=\"auto\"|\"flat\"|\"round\", tint=)",
        "uv_trim" => "uv_trim(\"sheet\", \"strip\", faces=, along=\"long\"|\"level\"|\"up\"|\"grid\", flip=false, real=false, offset=0, up=, wrap=, tint=)",
        "uv_fit" => "uv_fit(\"faces\", px=(x, y, w, h) from the image's top left | region=((u0,v0),(u1,v1)), fit=\"stretch\"|\"contain\"|\"cover\", turn=0|90|180|270, flip=false, group=\"each\"|\"all\", image=(w, h), up=, wrap=)",
        "texel_density" => "part | texel_density(512, faces=, texture=2048) sets pixels per metre; texel_density(part), texel_density() for the scene measure",
        _ => return None,
    })
}

fn pair(v: &Val, what: &str, ctx: &str) -> Result<[f64; 2], String> {
    match v {
        Val::List(l) if l.len() == 2 => Ok([l[0].as_num(ctx)?, l[1].as_num(ctx)?]),
        _ => Err(format!("{ctx}: {what} takes two numbers, e.g. (1, 0.5)")),
    }
}

/// `faces=` (or the first argument): `None` means the whole part.
fn faces(mesh: &PolyMesh, v: Option<&Val>, ctx: &str) -> Result<Vec<usize>, String> {
    let Some(v) = v else { return Ok((0..mesh.faces.len()).collect()) };
    let s = v.as_str(ctx).map_err(|_| format!("{ctx}: faces= must be a face selector such as \"top\""))?;
    let tagged: Vec<usize> = (0..mesh.faces.len()).filter(|&f| mesh.faces[f].has_tag(s)).collect();
    let f = if tagged.is_empty() { FaceSelector::parse_simple(s).map_err(|e| format!("{ctx}: {e}"))?.select(mesh) } else { tagged };
    if f.is_empty() {
        return Err(format!("{ctx}: faces=\"{s}\" matches no faces"));
    }
    Ok(f)
}

fn cut(mesh: &PolyMesh, list: &[usize], kw: &Kw, ctx: &str) -> Result<Vec<Chart>, String> {
    let up = kw.get("up").map(|v| v.as_vec3(ctx)).transpose()?;
    if up.is_some_and(|u| u.len_sq() < 1e-12) {
        return Err(format!("{ctx}: up must not be (0, 0, 0)"));
    }
    let wrap = text(kw, "wrap", ctx)?.map_or(Ok(Wrap::Auto), Wrap::parse).map_err(|e| format!("{ctx}: {e}"))?;
    Ok(uv_lay::charts(mesh, list, wrap, num(kw, "angle", 46.0, 1.0, 180.0, ctx)?, up))
}

fn find(p: &Parser, name: &str, ctx: &str) -> Result<Arc<Sheet>, String> {
    p.scene.sheets.get(name).cloned().ok_or_else(|| {
        let have: Vec<&str> = p.scene.sheets.keys().map(String::as_str).collect();
        let have = if have.is_empty() { "make one first with tile_sheet(...) or trim_sheet(...)".to_string() } else { format!("there are {}", have.join(", ")) };
        format!("{ctx}: there is no sheet '{name}'; {have}")
    })
}

const FEATHER: &[&str] = &["length", "width", "tip", "quill", "down", "barbs", "lean", "splits", "bend", "shaft", "seed"];
const ROW: &[&str] = &["keys", "count", "sheet", "strip", "under", "up", "cup", "droop", "roll", "stack", "segs", "taper", "vary", "bones", "tint", "seed"];

fn whole(kw: &Kw, k: &str, v: Option<&Val>, d: usize, lo: usize, hi: usize, ctx: &str) -> Result<usize, String> {
    let x = v.or_else(|| kw.get(k)).map_or(Ok(d as f64), |v| v.as_num(ctx))?;
    if x.fract() == 0.0 && (lo as f64..=hi as f64).contains(&x) { Ok(x as usize) } else { Err(format!("{ctx}: {k} must be a whole number {lo}..{hi} (got {})", fmt_num(x))) }
}

fn feather(p: &mut Parser, pos: &[Val], kw: &Kw, ctx: &str) -> Result<Val, String> {
    check_allowed_kwargs(kw, FEATHER, ctx)?;
    check_positional_count(pos.len(), Some(2), Some(FEATHER), ctx)?;
    let length = pos.first().or_else(|| kw.get("length")).ok_or(format!("{ctx}: missing length"))?.as_num(ctx)?;
    let width = match pos.get(1).or_else(|| kw.get("width")) {
        None => [length * 0.06, length * 0.11],
        Some(v @ Val::List(_)) => pair(v, "width", ctx)?,
        Some(v) => [v.as_num(ctx)? * 0.5; 2],
    };
    let f = Feather {
        length,
        width,
        tip: num(kw, "tip", 0.5, 0.0, 1.0, ctx)?,
        quill: num(kw, "quill", 0.12, 0.0, 0.8, ctx)?,
        down: num(kw, "down", 0.12, 0.0, 1.0, ctx)?,
        barbs: whole(kw, "barbs", None, 110, 8, 600, ctx)?,
        lean: num(kw, "lean", 1.0, 0.0, 4.0, ctx)?,
        splits: whole(kw, "splits", None, 3, 0, 24, ctx)?,
        bend: num(kw, "bend", 0.0, -1.0, 1.0, ctx)?,
        shaft: num(kw, "shaft", length * 0.018, 0.0, f64::MAX, ctx)?,
        seed: num(kw, "seed", 0.0, -1e6, 1e6, ctx)?,
    };
    let op = p.scene.next_op();
    f.mesh(op).map(Val::Mesh).map_err(|e| format!("{ctx}: {e}"))
}

/// `"name"`, `("name", u0, u1)` or a list of these: where on the sheet the pictures lie.
fn cells(s: &Sheet, v: &Val, ctx: &str) -> Result<Vec<Cell>, String> {
    let one = |n: &str, u: [f64; 2]| s.strip(n).map(|s| Cell { u, v: [s.v0, s.v1] }).map_err(|e| format!("{ctx}: {e}"));
    match v {
        Val::List(l) if l.len() == 3 && matches!(l[1], Val::Num(_)) => Ok(vec![one(l[0].as_str(ctx)?, [l[1].as_num(ctx)?, l[2].as_num(ctx)?])?]),
        Val::List(l) if !l.is_empty() => Ok(l.iter().map(|v| cells(s, v, ctx)).collect::<Result<Vec<_>, _>>()?.concat()),
        v => Ok(vec![one(v.as_str(ctx)?, [0.0, 1.0])?]),
    }
}

fn feather_row(p: &mut Parser, pos: &[Val], kw: &Kw, ctx: &str) -> Result<Val, String> {
    check_allowed_kwargs(kw, ROW, ctx)?;
    check_positional_count(pos.len(), Some(2), Some(ROW), ctx)?;
    let shape = || format!("{ctx}: the first argument is a list of rows (x,y,z, dx,dy,dz, length, width)");
    let Some(Val::List(l)) = pos.first().or_else(|| kw.get("keys")) else { return Err(shape()) };
    let ups = match kw.get("up") {
        None => vec![Vec3::Z; l.len()],
        Some(Val::List(u)) if matches!(u.first(), Some(Val::List(_))) => u.iter().map(|v| v.as_vec3(ctx)).collect::<Result<Vec<_>, _>>()?,
        Some(v) => vec![v.as_vec3(ctx)?; l.len()],
    };
    if ups.len() != l.len() {
        return Err(format!("{ctx}: up= takes one direction, or one for each of the {} keys (got {})", l.len(), ups.len()));
    }
    let keys = l.iter().zip(ups).map(|(k, up)| {
        let Val::List(k) = k else { return Err(shape()) };
        let k: Vec<f64> = k.iter().map(|v| v.as_num(ctx)).collect::<Result<_, _>>()?;
        if k.len() != 8 || k.iter().any(|x| !x.is_finite()) { return Err(shape()) }
        Ok(Key { root: Vec3::new(k[0], k[1], k[2]), dir: Vec3::new(k[3], k[4], k[5]), up, length: k[6], width: k[7] })
    }).collect::<Result<Vec<_>, String>>()?;
    let sheet = find(p, kw.get("sheet").ok_or(format!("{ctx}: needs sheet=\"name\" of a trim_sheet(..., cutout=true)"))?.as_str(ctx)?, ctx)?;
    let bones = match kw.get("bones") {
        None => Vec::new(),
        Some(Val::List(l)) => l.iter().map(|v| v.as_str(ctx).map(str::to_string)).collect::<Result<Vec<_>, _>>()?,
        Some(v) => vec![v.as_str(ctx)?.to_string()],
    };
    let segs = kw.get("segs").map_or(Ok([5.0, 2.0]), |v| pair(v, "segs", ctx))?;
    if segs.iter().any(|s| s.fract() != 0.0 || !(1.0..=32.0).contains(s)) {
        return Err(format!("{ctx}: segs takes two whole numbers 1..32 (along, across)"));
    }
    let taper = kw.get("taper").map_or(Ok([0.5, 1.0]), |v| pair(v, "taper", ctx))?;
    if taper.iter().any(|t| !(0.0..=1.0).contains(t)) {
        return Err(format!("{ctx}: taper takes two shares 0..1 (at the quill, at the tip)"));
    }
    let any = 1e9;
    let row = Row {
        keys,
        count: whole(kw, "count", pos.get(1), 1, 1, 2000, ctx)?,
        cup: num(kw, "cup", 0.08, -2.0, 2.0, ctx)?,
        droop: num(kw, "droop", 0.03, -2.0, 2.0, ctx)?,
        roll: num(kw, "roll", 0.0, -180.0, 180.0, ctx)?,
        stack: num(kw, "stack", 0.0, -any, any, ctx)?,
        segs: segs.map(|s| s as usize),
        taper,
        vary: num(kw, "vary", 0.03, 0.0, 1.0, ctx)?,
        seed: num(kw, "seed", 0.0, -1e6, 1e6, ctx)?,
        cells: cells(&sheet, kw.get("strip").ok_or(format!("{ctx}: needs strip=, the picture on the sheet (it has {})", sheet.strip_names()))?, ctx)?,
        under: kw.get("under").map_or(Ok(Vec::new()), |v| cells(&sheet, v, ctx))?,
        bones: bones.len(),
    };
    let op = p.scene.next_op();
    let Cards { mut mesh, weights } = row.cards(op).map_err(|e| format!("{ctx}: {e}"))?;
    let all: Vec<usize> = (0..mesh.faces.len()).collect();
    wear(&mut mesh, &sheet, &all, kw, ctx)?;
    // One card for each side lies where the other lies: each shows its own face alone.
    mesh.materials.iter_mut().for_each(|m| m.double_sided = row.under.is_empty());
    for (k, n) in bones.iter().enumerate() {
        let mut g = marmor_core::vgroups::Group::open(&mut mesh, n).map_err(|e| format!("{ctx}: {e}"))?;
        for (i, &(b, t)) in weights.iter().enumerate() {
            let w = if b == k { 1.0 - t } else if b + 1 == k { t } else { 0.0 };
            if w > 1e-6 {
                g.set(i, w);
            }
        }
        g.write(&mut mesh);
    }
    mesh.own_uvs = true;
    Ok(Val::Mesh(mesh))
}

fn wear(mesh: &mut PolyMesh, s: &Sheet, list: &[usize], kw: &Kw, ctx: &str) -> Result<(), String> {
    let mut m = s.material.clone();
    if let Some(t) = kw.get("tint") {
        // Same images, another multiplier: a cheap variation.
        m.color = t.as_rgba(ctx)?;
        m.color[3] = 1.0;
        m.name = format!("{}_{}", m.name, m.color[..3].iter().map(|c| format!("{:02x}", (c * 255.0).round() as u8)).collect::<String>());
    }
    if list.len() == mesh.faces.len() {
        mesh.assign_material(m, None);
        return Ok(());
    }
    if mesh.materials.is_empty() {
        mesh.materials.push(marmor_core::Material::default());
    }
    let id = mesh.add_material(m);
    list.iter().for_each(|&f| mesh.faces[f].mat_id = id);
    Ok(())
}

fn metres(p: &Parser) -> f64 {
    p.scene.unit.meters_per_unit()
}

fn near(p: &Parser, density: f64) -> String {
    let d = density / metres(p);
    let s = texel::sharp_from(d);
    format!("{} px per m, sharp from {}", fmt_num(d.round()), if s < 0.1 { format!("{:.0} cm", s * 100.0) } else { format!("{s:.1} m") })
}

pub(super) fn dispatch(p: &mut Parser, mesh: &PolyMesh, op: &str, pos: &[Val], kw: &Kw, ctx: &str) -> Option<Result<PolyMesh, String>> {
    if !OPS.contains(&op) {
        return None;
    }
    let res = match op {
        "uv_tile" => tile(p, mesh, pos, kw, ctx),
        "uv_trim" => trim(p, mesh, pos, kw, ctx),
        "uv_fit" => fit(p, mesh, pos, kw, ctx),
        _ => density(p, mesh, pos, kw, ctx),
    };
    if res.is_ok() {
        // mat() warned about missing UVs a moment ago: this op made them.
        let line = ctx.split(" |").next().unwrap_or(ctx);
        p.scene.eval_warnings.retain(|w| !(w.starts_with(line) && w.contains("textured faces have no UVs")));
    }
    Some(res.map_err(|e| with_usage(op, e)))
}

fn with_usage(op: &str, e: String) -> String {
    match usage(op) {
        Some(u) if e.contains("must") || e.contains("takes") || e.contains("needs") => format!("{e}; usage: {u}"),
        _ => e,
    }
}

fn tile(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &Kw, ctx: &str) -> Result<PolyMesh, String> {
    let mut out = mesh.clone();
    let list = faces(mesh, kw.get("faces"), ctx)?;
    let first = pos.first().or_else(|| kw.get("sheet"));
    let scale = num(kw, "scale", 1.0, 1e-3, 1e3, ctx)?;
    let size = match (first, kw.get("size")) {
        (Some(Val::Str(name)), None) => {
            let s = find(p, name, ctx)?;
            if !s.strips.is_empty() {
                return Err(format!("{ctx}: '{name}' is a trim sheet; use uv_trim(\"{name}\", \"{}\")", s.strips[0].name));
            }
            wear(&mut out, &s, &list, kw, ctx)?;
            s.size
        }
        (Some(Val::Str(_)), Some(_)) => return Err(format!("{ctx}: a sheet has its own size; use scale= to make it larger or smaller here")),
        (None, None) => return Err(format!("{ctx}: needs a sheet's name, or size= for the material the part has")),
        (Some(v), None) | (None, Some(v)) => {
            if let Val::Num(n) = v {
                // One number is the width; the image's proportions give the height.
                let shape = mesh.materials.get(mesh.faces[list[0]].mat_id as usize).and_then(texel::image_size);
                [*n, n * shape.map_or(1.0, |(w, h)| h as f64 / w as f64)]
            } else {
                pair(v, "size", ctx)?
            }
        }
        (Some(_), Some(_)) => return Err(format!("{ctx}: takes a sheet's name or size=, not both")),
    };
    if size.iter().any(|s| !(s.is_finite() && *s > 0.0)) {
        return Err(format!("{ctx}: size must be a positive length"));
    }
    let offset = kw.get("offset").map(|v| pair(v, "offset", ctx)).transpose()?.unwrap_or([0.0; 2]);
    let charts = cut(mesh, &list, kw, ctx)?;
    uv_lay::lay_tile(&mut out, &charts, size.map(|s| s * scale), num(kw, "turn", 0.0, -360.0, 360.0, ctx)?, offset);
    Ok(out)
}

fn trim(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &Kw, ctx: &str) -> Result<PolyMesh, String> {
    let mut out = mesh.clone();
    let get = |i: usize, key: &str| pos.get(i).or_else(|| kw.get(key)).ok_or(format!("{ctx}: needs a sheet and one of its strips")).and_then(|v| v.as_str(ctx));
    let s = find(p, get(0, "sheet")?, ctx)?;
    if pos.len() < 2 && !kw.contains_key("strip") && !s.strips.is_empty() {
        return Err(format!("{ctx}: needs one of the strips of '{}': {}", s.name, s.strip_names()));
    }
    let strip = s.strip(if s.strips.is_empty() { "" } else { get(1, "strip")? }).map_err(|e| format!("{ctx}: {e}"))?.clone();
    let list = faces(mesh, kw.get("faces"), ctx)?;
    let o = StripOptions {
        along: text(kw, "along", ctx)?.map_or(Ok(Along::Long), Along::parse).map_err(|e| format!("{ctx}: {e}"))?,
        flip: flag(kw, "flip", false, ctx)?,
        real: flag(kw, "real", false, ctx)?,
        offset: kw.get("offset").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.0),
    };
    let grown = if o.along == Along::Grid {
        if kw.contains_key("up") || kw.contains_key("wrap") {
            return Err(format!("{ctx}: along=\"grid\" follows the quads of the ribbon; leave up= and wrap= out"));
        }
        let grown = marmor_core::uv_rectify::uv_ribbon(&mut out, &list, &strip, s.size[0], &o).map_err(|e| format!("{ctx}: {e}"))?;
        wear(&mut out, &s, &list, kw, ctx)?;
        grown
    } else {
        let mut charts = cut(mesh, &list, kw, ctx)?;
        if !kw.contains_key("up") {
            // Along the beam itself, however it leans.
            charts.iter_mut().for_each(Chart::square);
        }
        wear(&mut out, &s, &list, kw, ctx)?;
        uv_lay::lay_strip(&mut out, &mut charts, &strip, s.size[0], &o)
    };
    let (mut large, mut worst) = (0, 1.0f64);
    for g in grown {
        large += usize::from(g > 2.0);
        worst = worst.fmax(g);
    }
    if large > 0 {
        let say = near(p, s.density() / worst);
        p.scene.push_warning(format!("{ctx}: strip '{}' is {} high and is enlarged up to {worst:.1} times on {large} surface(s) ({say}); use a taller strip or uv_tile there", strip.name, fmt_num((strip.height * 1000.0).round() / 1000.0)));
    }
    Ok(out)
}

fn fit(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &Kw, ctx: &str) -> Result<PolyMesh, String> {
    let list = faces(mesh, pos.first().or_else(|| kw.get("faces")), ctx)?;
    let own = mesh.materials.get(mesh.faces[list[0]].mat_id as usize).and_then(texel::image_size).map(|(w, h)| [w as f64, h as f64]);
    let image = kw.get("image").map(|v| pair(v, "image", ctx)).transpose()?.or(own);
    if image.is_some_and(|i| i.iter().any(|v| v.is_nan() || *v < 1.0)) {
        return Err(format!("{ctx}: image must be the picture's width and height in pixels"));
    }
    let rect = match (kw.get("px"), kw.get("region")) {
        (Some(_), Some(_)) => return Err(format!("{ctx}: takes px= or region=, not both")),
        (Some(Val::List(l)), None) if l.len() == 4 => {
            let r: Vec<f64> = l.iter().map(|v| v.as_num(ctx)).collect::<Result<_, _>>()?;
            let [w, h] = image.ok_or(format!("{ctx}: px= needs the picture's size: put mat(..., color_map=\"file.png\") before uv_fit, or pass image=(width, height)"))?;
            if !(r[2] > 0.0 && r[3] > 0.0) || r[0] < 0.0 || r[1] < 0.0 || r[0] + r[2] > w || r[1] + r[3] > h {
                return Err(format!("{ctx}: px=({}, {}, {}, {}) must lie inside the picture, which is {} x {} px", fmt_num(r[0]), fmt_num(r[1]), fmt_num(r[2]), fmt_num(r[3]), fmt_num(w), fmt_num(h)));
            }
            [r[0] / w, 1.0 - (r[1] + r[3]) / h, (r[0] + r[2]) / w, 1.0 - r[1] / h]
        }
        (Some(_), None) => return Err(format!("{ctx}: px takes (x, y, width, height) in pixels from the picture's top left")),
        (None, Some(Val::List(l))) if l.len() == 2 => {
            let (a, b) = (pair(&l[0], "region", ctx)?, pair(&l[1], "region", ctx)?);
            [a[0], a[1], b[0], b[1]]
        }
        (None, Some(_)) => return Err(format!("{ctx}: region takes ((u0, v0), (u1, v1))")),
        (None, None) => [0.0, 0.0, 1.0, 1.0],
    };
    if rect[2] - rect[0] == 0.0 || rect[3] - rect[1] == 0.0 {
        return Err(format!("{ctx}: region must have a width and a height"));
    }
    let how = text(kw, "fit", ctx)?.map_or(Ok(Fit::Stretch), Fit::parse).map_err(|e| format!("{ctx}: {e}"))?;
    if how != Fit::Stretch && image.is_none() {
        return Err(format!("{ctx}: fit=\"contain\" and \"cover\" need the picture's proportions: put mat(..., color_map=\"file.png\") before uv_fit, or pass image=(width, height)"));
    }
    let turn = num(kw, "turn", 0.0, -270.0, 270.0, ctx)?;
    if turn % 90.0 != 0.0 {
        return Err(format!("{ctx}: turn must be 0, 90, 180 or 270"));
    }
    let mut charts = cut(mesh, &list, kw, ctx)?;
    match text(kw, "group", ctx)?.unwrap_or("each") {
        "each" => {}
        "all" => charts = uv_lay::join_facing(mesh, charts),
        g => return Err(format!("{ctx}: group '{g}' (use \"each\": every surface gets the whole picture, or \"all\": surfaces that look the same way share one)")),
    }
    if !kw.contains_key("up") {
        charts.iter_mut().for_each(Chart::square);
    }
    // The picture turns counter-clockwise on the face, so the face turns clockwise under it.
    charts.iter_mut().for_each(|c| c.turn(-(turn / 90.0) as i32));
    let mut out = mesh.clone();
    let shape = image.map_or(1.0, |i| i[0] / i[1]);
    let pulled = uv_lay::lay_rect(&mut out, &charts, rect, shape, how, flag(kw, "flip", false, ctx)?);
    if image.is_some() && pulled > 1.25 {
        p.scene.push_note(format!("{ctx}: the picture is pulled out of proportion {pulled:.1} times to fill the surface; fit=\"cover\" crops it instead, fit=\"contain\" shows all of it"));
    }
    if own.is_none() && charts.len() > 1 && how == Fit::Stretch && kw.is_empty() {
        p.scene.push_note(format!("{ctx}: the whole picture lies on each of {} surfaces", charts.len()));
    }
    Ok(out)
}

fn assumed(kw: &Kw, ctx: &str) -> Result<usize, String> {
    Ok(num(kw, "texture", texel::ASSUMED_SIDE as f64, 1.0, 65536.0, ctx)? as usize)
}

fn density(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &Kw, ctx: &str) -> Result<PolyMesh, String> {
    let list = faces(mesh, kw.get("faces"), ctx)?;
    let (side, m) = (assumed(kw, ctx)?, metres(p));
    let Some(v) = pos.first() else {
        let d = texel::measure([(mesh, Some(&list[..]))], side).ok_or(format!("{ctx}: these faces have no UVs yet"))?;
        let guess = if d.assumed { format!("; no image yet, so for a {side} px one") } else { String::new() };
        p.scene.push_note(format!("texel density: {}{guess}", texel::describe(&d, m)));
        return Ok(mesh.clone());
    };
    let want = v.as_num(ctx)?;
    if !(want.is_finite() && want > 0.0) {
        return Err(format!("{ctx}: the density must be a positive number of pixels per metre (got {want})"));
    }
    let mut out = mesh.clone();
    let (n, before) = texel::set_density(&mut out, (list.len() < mesh.faces.len()).then_some(&list[..]), want * m, side).map_err(|e| format!("{ctx}: {e}"))?;
    let say = near(p, want * m);
    let largest = out.faces.iter().flat_map(|f| &f.uvs).flatten().fold((f32::INFINITY, f32::NEG_INFINITY), |r, &x| (Fmath::fmin(r.0, x), Fmath::fmax(r.1, x)));
    let past = if largest.1 - largest.0 > 1.001 { "; the UVs now reach past the picture, which suits one that repeats" } else { "" };
    p.scene.push_note(format!("texel density: {n} island(s) from {} to {say}{past}", fmt_num((before / m).round())));
    Ok(out)
}

/// Statements. `None` when the call is not ours (`texel_density(part)` is the pipe op).
pub(super) fn call(p: &mut Parser, name: &str, pos: &[Val], kw: &Kw, ctx: &str) -> Option<Result<Val, String>> {
    if !CALLS.contains(&name) || matches!(pos.first(), Some(Val::Mesh(_))) {
        return None;
    }
    let res = match name {
        "texel_density" => measure_scene(p, pos, kw, ctx),
        "feather" => feather(p, pos, kw, ctx),
        "feather_row" => feather_row(p, pos, kw, ctx),
        _ => make(p, name, pos, kw, ctx),
    };
    Some(res.map_err(|e| with_usage(name, e)))
}

fn measure_scene(p: &mut Parser, pos: &[Val], kw: &Kw, ctx: &str) -> Result<Val, String> {
    check_allowed_kwargs(kw, &["parts", "texture"], ctx)?;
    check_positional_count(pos.len(), Some(1), Some(&["parts", "texture"]), ctx)?;
    let list = super::paint_ops::part_list(kw, pos.first(), ctx)?;
    // What a player sees: neither the collision shape nor the lower levels.
    let names: Vec<String> = if list.is_empty() { p.scene.part_names().into_iter().filter(|n| !p.scene.is_secondary(n)).collect() } else { list };
    let (side, m) = (assumed(kw, ctx)?, metres(p));
    let mut meshes = Vec::new();
    for n in &names {
        meshes.push((n.clone(), Arc::clone(p.scene.get_part(n).map_err(|e| format!("{ctx}: {e}"))?)));
    }
    let all = texel::measure(meshes.iter().map(|x| (&*x.1, None)), side).ok_or(format!("{ctx}: no part has UVs yet"))?;
    let mut each: Vec<(f64, &str)> = meshes.iter().filter_map(|x| texel::measure([(&*x.1, None)], side).map(|d| (d.median / m, x.0.as_str()))).collect();
    each.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut s = format!("texel density of {} part(s): {}", meshes.len(), texel::describe(&all, m));
    if all.assumed {
        s.push_str(&format!("; parts without an image count as {side} px"));
    }
    if each.len() > 1 {
        s.push_str(&format!("; lowest: {}", each.iter().take(4).map(|e| format!("{} {}", e.1, fmt_num(e.0.round()))).collect::<Vec<_>>().join(", ")));
    }
    p.scene.push_note(s);
    Ok(Val::Num(all.median / m))
}

fn model(p: &Parser, name: &str, ctx: &str) -> Result<PolyMesh, String> {
    match p.vars.get(name) {
        Some(Val::Mesh(m)) => Ok(m.clone()),
        _ => p.scene.get_part(name).map(|m| PolyMesh::clone(m)).map_err(|e| format!("{ctx}: {e}")),
    }
}

fn make(p: &mut Parser, op: &str, pos: &[Val], kw: &Kw, ctx: &str) -> Result<Val, String> {
    let strips = op == "trim_sheet";
    let name = pos.first().ok_or(format!("{ctx}: needs a name first"))?.as_str(ctx)?.to_string();
    let images = kw.keys().any(|k| k.ends_with("_map"));
    check_allowed_kwargs(kw, if images { IMAGES } else { BAKED }, ctx)?;
    check_positional_count(pos.len(), Some(if images { 1 } else { 2 }), Some(if images { IMAGES } else { BAKED }), ctx)?;
    let made = if images {
        if strips != kw.contains_key("strips") {
            return Err(if strips { format!("{ctx}: needs strips=[(\"name\", first row, last row), ...] in pixels from the top") } else { format!("{ctx}: strips= is for trim_sheet") });
        }
        let blank = PolyMesh::new();
        let material = material_from(p.scene, &blank, kw, &[Val::Str(name.clone())], None, ctx)?;
        let (w, h) = texel::image_size(&material).ok_or(format!("{ctx}: the image has no size"))?;
        let size = match kw.get("size") {
            Some(v @ Val::List(_)) => pair(v, "size", ctx)?,
            Some(v) => { let s = v.as_num(ctx)?; [s, s * h as f64 / w as f64] }
            None => return Err(format!("{ctx}: needs size=, the real width the whole picture shows")),
        };
        if size.iter().any(|s| !(s.is_finite() && *s > 0.0)) {
            return Err(format!("{ctx}: size must be a positive length"));
        }
        let mut list = Vec::new();
        if let Some(v) = kw.get("strips") {
            let bad = || format!("{ctx}: strips takes [(\"name\", first row, last row), ...] in pixels from the top");
            let Val::List(l) = v else { return Err(bad()) };
            for s in l {
                match s {
                    Val::List(t) if t.len() == 3 => list.push((t[0].as_str(ctx)?.to_string(), t[1].as_num(ctx)?, t[2].as_num(ctx)?)),
                    _ => return Err(bad()),
                }
            }
        }
        Sheet::from_images(&name, material, size, &list).map_err(|e| format!("{ctx}: {e}"))?
    } else {
        let size = length(kw, "size", 2.0, ctx)?;
        let o = bake_options(p, kw, "resolution", 2048, &name, ctx)?;
        let cutout = flag(kw, "cutout", false, ctx)?;
        let from = pos.get(1).or_else(|| kw.get(if strips { "parts" } else { "part" })).ok_or(format!("{ctx}: needs {} to photograph, or images (color_map=)", if strips { "the parts" } else { "a part" }))?;
        if strips {
            let names = super::paint_ops::names(Some(from), "the strips", ctx)?;
            let models: Vec<(String, PolyMesh)> = names.iter().map(|n| model(p, n, ctx).map(|m| (n.clone(), m))).collect::<Result<_, _>>()?;
            let refs: Vec<(String, &PolyMesh)> = models.iter().map(|m| (m.0.clone(), &m.1)).collect();
            sheet::bake_trim(&name, &refs, size, &o, cutout, &mut p.scene.bake_masks).map_err(|e| format!("{ctx}: {e}"))?
        } else {
            let (n, m) = match from {
                Val::Mesh(m) => ("the part".to_string(), m.clone()),
                v => { let n = v.as_str(ctx)?; (n.to_string(), model(p, n, ctx)?) }
            };
            sheet::bake_tile(&name, (&n, &m), size, &o, cutout, &mut p.scene.bake_masks).map_err(|e| format!("{ctx}: {e}"))?
        }
    };
    let short = |v: f64| fmt_num((v * 1000.0).round() / 1000.0);
    let (w, h) = texel::image_size(&made.material).unwrap_or((0, 0));
    let mut s = format!("{op} '{name}': {w}x{h} px over {} x {} ({})", short(made.size[0]), short(made.size[1]), near(p, made.density()));
    if strips {
        let used: f64 = made.strips.iter().map(|s| s.v1 - s.v0).sum();
        s.push_str(&format!("; {} strips: {}; {:.0} % free", made.strips.len(), made.strips.iter().map(|x| format!("{} {}", x.name, short(x.height))).collect::<Vec<_>>().join(", "), (1.0 - used) * 100.0));
    }
    p.scene.push_note(s);
    p.scene.sheets.insert(name, Arc::new(made));
    Ok(Val::Num(1.0))
}
