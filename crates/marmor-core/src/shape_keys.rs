//! Colour attributes, face sets, shape keys and the per-vertex data the exporters and the preview
//! renderer read from the stored layers (parity backlog F3): `COLOR_0`, glTF morph targets.

use crate::fmath::Fmath;
use crate::attributes::{self as at, AttrType, Domain, Role};
use crate::math::Vec3;
use crate::mesh::PolyMesh;

/// Layer name of the face sets (Blender `.sculpt_face_set`).
pub const FACE_SET: &str = "face_set";
/// Layer name of the sculpt mask (Blender `.sculpt_mask`).
pub const SCULPT_MASK: &str = "sculpt_mask";

/// Index of the sculpt mask layer, created (all 0) when missing. The mask is one kind of layer
/// whichever op writes it: a generic float point layer, as Blender's `.sculpt_mask` and as the
/// mask brush keeps it. A mask begun as a vertex group (`vgroup("sculpt_mask", ...)`) is turned
/// into that layer here: its weights stay, its group membership goes (a mask has none: unmasked
/// vertices are 0).
pub fn ensure_mask(mesh: &mut PolyMesh) -> Result<usize, String> {
    let li = at::ensure_layer(mesh, SCULPT_MASK, Domain::Point, AttrType::Float, Role::Generic)?;
    let members = at::members_name(SCULPT_MASK);
    if mesh.attrs.layers[li].role == Role::Generic && !mesh.attrs.layers.iter().any(|l| l.name == members) {
        return Ok(li);
    }
    mesh.attrs.layers[li].role = Role::Generic;
    mesh.attrs.layers.retain(|l| l.name != members);
    Ok(mesh.attrs.layers.iter().position(|l| l.name == SCULPT_MASK).unwrap_or(li))
}

/// The colour layer that `.glb` writes as `COLOR_0` and the renderer shows: the first colour
/// layer, or the one named `active` when it exists.
pub fn active_color(mesh: &PolyMesh) -> Option<&at::Layer> {
    let ls = at::layers(mesh);
    ls.iter().find(|l| l.ty == AttrType::Color && l.name == "active").or_else(|| ls.iter().find(|l| l.ty == AttrType::Color))
}

/// Display (sRGB) colour of every face corner (in face order) from the active colour layer.
pub fn corner_colors(mesh: &PolyMesh) -> Option<Vec<[f32; 4]>> {
    let l = active_color(mesh)?;
    let vals = at::adapt(mesh, l, Domain::Corner);
    Some(vals.chunks(4).map(|c| [c[0], c[1], c[2], c[3]]).collect())
}

/// How [`turn_colors`] moves the corner colours of a face.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorTurn {
    /// Blender's Rotate Colors (clockwise): each corner takes the colour of the corner before it.
    Rotate,
    /// Rotate Colors, counter-clockwise: each corner takes the colour of the corner after it.
    RotateCcw,
    /// Reverse Colors: the corner order of the colours is reversed.
    Reverse,
}

/// Index in `mesh.attrs.layers` of the colour layer `name`, or of the active one.
fn color_layer_index(mesh: &PolyMesh, name: Option<&str>) -> Result<usize, String> {
    let l = match name {
        Some(n) => at::layer(mesh, n).filter(|l| l.ty == AttrType::Color).ok_or_else(|| format!("the part has no colour layer '{n}'"))?,
        None => active_color(mesh).ok_or("the part has no colour layer")?,
    };
    mesh.attrs.layers.iter().position(|x| x.name == l.name).ok_or_else(|| "colour layer not found".to_string())
}

/// Blender's Rotate / Reverse Colors on the faces `faces` (`None` = all) of a colour layer (the
/// active one when `name` is `None`). Only face-corner colours turn; a point layer is left as it
/// is, as in Blender. Returns the part and the number of faces turned.
pub fn turn_colors(mesh: &PolyMesh, name: Option<&str>, faces: Option<&[usize]>, how: ColorTurn) -> Result<(PolyMesh, usize), String> {
    let li = color_layer_index(mesh, name)?;
    let mut out = mesh.clone();
    if out.attrs.layers[li].domain != Domain::Corner {
        return Ok((out, 0));
    }
    let mut pick = vec![faces.is_none(); mesh.faces.len()];
    for &f in faces.unwrap_or(&[]) {
        if f < pick.len() {
            pick[f] = true;
        }
    }
    let data = &mut out.attrs.layers[li].data;
    let mut start = 0;
    let mut n = 0;
    for (fi, f) in mesh.faces.iter().enumerate() {
        let k = f.verts.len();
        if pick[fi] && k > 1 {
            let old: Vec<f32> = data[start * 4..(start + k) * 4].to_vec();
            for i in 0..k {
                let src = match how {
                    ColorTurn::Rotate => (i + k - 1) % k,
                    ColorTurn::RotateCcw => (i + 1) % k,
                    ColorTurn::Reverse => k - 1 - i,
                };
                data[(start + i) * 4..(start + i + 1) * 4].copy_from_slice(&old[src * 4..(src + 1) * 4]);
            }
            n += 1;
        }
        start += k;
    }
    Ok((out, n))
}

/// Blender's Convert Color Attribute: move the layer to `domain` (point or corner) and / or store
/// it as 8-bit colour (`byte`). Point to corner copies; corner to point averages the corners of
/// each vertex in linear light for float colours and in sRGB bytes (rounded down) for byte
/// colours, as Blender. `byte` rounds every channel to the nearest 1/255 of its sRGB value.
pub fn convert_color(mesh: &PolyMesh, name: Option<&str>, domain: Domain, byte: bool) -> Result<PolyMesh, String> {
    if !matches!(domain, Domain::Point | Domain::Corner) {
        return Err("colour attributes live on \"point\" or \"corner\"".into());
    }
    let li = color_layer_index(mesh, name)?;
    let mut out = mesh.clone();
    let l = &mesh.attrs.layers[li];
    let mut data = if l.domain == domain {
        l.data.clone()
    } else if domain == Domain::Corner {
        at::adapt(mesh, l, Domain::Corner)
    } else {
        let nv = mesh.verts.len();
        let mut sum = vec![0f64; nv * 4];
        let mut cnt = vec![0u32; nv];
        let mut c = 0;
        for f in &mesh.faces {
            for &v in &f.verts {
                for k in 0..4 {
                    let x = l.data[c * 4 + k];
                    sum[v * 4 + k] += if byte {
                        (x.clamp(0.0, 1.0) * 255.0).round() as f64
                    } else if k < 3 {
                        crate::export::srgb_to_linear(x) as f64
                    } else {
                        x as f64
                    };
                }
                cnt[v] += 1;
                c += 1;
            }
        }
        let mut d = vec![1f32; nv * 4];
        for v in 0..nv {
            if cnt[v] == 0 {
                continue;
            }
            for k in 0..4 {
                let m = sum[v * 4 + k] / cnt[v] as f64;
                d[v * 4 + k] = if byte {
                    (m + 1e-9).floor() as f32 / 255.0
                } else if k < 3 {
                    crate::export::linear_to_srgb(m as f32)
                } else {
                    m as f32
                };
            }
        }
        d
    };
    if byte {
        for x in &mut data {
            *x = (x.clamp(0.0, 1.0) * 255.0).round() / 255.0;
        }
    }
    let lo = &mut out.attrs.layers[li];
    lo.domain = domain;
    lo.data = data;
    Ok(out)
}

/// Shape keys in layer order: name and per-vertex offset from the basis.
pub fn shape_keys(mesh: &PolyMesh) -> Vec<(String, Vec<Vec3>)> {
    at::layers(mesh)
        .iter()
        .filter(|l| l.role == Role::ShapeKey && l.domain == Domain::Point && l.ty == AttrType::Vec3)
        .map(|l| (l.name.clone(), l.data.chunks(3).map(|c| Vec3::new(c[0] as f64, c[1] as f64, c[2] as f64)).collect()))
        .collect()
}

/// Store a shape key: `offsets[v]` = key position - basis position.
pub fn set_shape_key(mesh: &mut PolyMesh, name: &str, offsets: &[Vec3]) -> Result<(), String> {
    if offsets.len() != mesh.verts.len() {
        return Err(format!("shape key '{name}' needs {} offsets (got {})", mesh.verts.len(), offsets.len()));
    }
    if offsets.iter().any(|o| !o.is_finite()) {
        return Err(format!("shape key '{name}' has non-finite offsets"));
    }
    let fresh = at::layer(mesh, name).is_none();
    let li = at::ensure_layer(mesh, name, Domain::Point, AttrType::Vec3, Role::ShapeKey)?;
    let l = &mut mesh.attrs.layers[li];
    for (i, o) in offsets.iter().enumerate() {
        l.data[i * 3] = o.x as f32;
        l.data[i * 3 + 1] = o.y as f32;
        l.data[i * 3 + 2] = o.z as f32;
    }
    if fresh {
        // A new key starts with Blender's defaults (a stale entry of the same name goes).
        mesh.attrs.shape_meta.retain(|m| m.name != name);
    }
    Ok(())
}

fn no_key(keys: &[(String, Vec<Vec3>)], name: &str) -> String {
    let have: Vec<&str> = keys.iter().map(|(n, _)| n.as_str()).collect();
    format!("the part has no shape key '{name}'{}", if have.is_empty() { String::new() } else { format!(" (it has: {})", have.join(", ")) })
}

/// Settings of a key (defaults when none were set).
pub fn meta(mesh: &PolyMesh, name: &str) -> at::ShapeMeta {
    mesh.attrs.shape_meta.iter().find(|m| m.name == name).cloned().unwrap_or(at::ShapeMeta { name: name.to_string(), ..Default::default() })
}

/// Blender's key interpolation types for absolute evaluation.
pub const INTERPOLATIONS: &[&str] = &["linear", "cardinal", "catmull_rom", "bspline"];

/// Changes to a key's settings: `None` leaves a setting as it is (`Some(None)` clears it).
#[derive(Debug, Clone, Default)]
pub struct MetaEdit {
    /// Relative To (`Some(None)` = the basis).
    pub relative_to: Option<Option<String>>,
    pub frame: Option<f64>,
    /// Vertex Group (`Some(None)` = none).
    pub vgroup: Option<Option<String>>,
    pub slider_min: Option<f64>,
    pub slider_max: Option<f64>,
    pub mute: Option<bool>,
    /// One of [`INTERPOLATIONS`].
    pub interpolation: Option<String>,
}

/// Set a key's Relative To (`Some(None)` = the basis) and / or absolute frame. Refuses a
/// reference to a missing key or a cycle.
pub fn set_meta(mesh: &mut PolyMesh, name: &str, relative_to: Option<Option<String>>, frame: Option<f64>) -> Result<(), String> {
    edit_meta(mesh, name, &MetaEdit { relative_to, frame, ..Default::default() })
}

/// Change a key's settings (see [`MetaEdit`]). Refuses a reference to a missing key, a cycle,
/// a missing vertex group, a range outside Blender's -10..10 or with min >= max, and an unknown
/// interpolation.
pub fn edit_meta(mesh: &mut PolyMesh, name: &str, e: &MetaEdit) -> Result<(), String> {
    let keys = shape_keys(mesh);
    if !keys.iter().any(|(n, _)| n == name) {
        return Err(no_key(&keys, name));
    }
    let mut m = meta(mesh, name);
    if let Some(r) = &e.relative_to {
        if let Some(r) = r {
            if !keys.iter().any(|(n, _)| n == r) {
                return Err(format!("relative_to: {}", no_key(&keys, r)));
            }
            // Walk the chain: it must end at the basis.
            let mut cur = Some(r.clone());
            let mut steps = 0;
            while let Some(c) = cur {
                if c == name || steps > keys.len() {
                    return Err(format!("shape key '{name}' relative to '{r}' makes a cycle"));
                }
                cur = meta(mesh, &c).relative_to;
                steps += 1;
            }
        }
        m.relative_to = r.clone();
    }
    if let Some(f) = e.frame {
        if !f.is_finite() {
            return Err("frame must be finite".into());
        }
        m.frame = Some(f);
    }
    if let Some(g) = &e.vgroup {
        if let Some(g) = g {
            // The shared lookup of every vgroup= reader: a vertex group or any float point layer
            // (the sculpt mask among them), read as weights.
            crate::vgroups::index(mesh, g).map_err(|e| format!("vgroup: {e}"))?;
        }
        m.vgroup = g.clone();
    }
    for (v, slot, what) in [(e.slider_min, &mut m.slider_min, "slider_min"), (e.slider_max, &mut m.slider_max, "slider_max")] {
        if let Some(v) = v {
            if !(-10.0..=10.0).contains(&v) {
                return Err(format!("{what} must lie in -10..10 (Blender's range), got {v}"));
            }
            *slot = Some(v);
        }
    }
    let (lo, hi) = range(&m);
    if lo >= hi {
        return Err(format!("slider_min ({lo}) must be below slider_max ({hi})"));
    }
    if let Some(mu) = e.mute {
        m.mute = mu;
    }
    if let Some(i) = &e.interpolation {
        let i = i.to_ascii_lowercase();
        if !INTERPOLATIONS.contains(&i.as_str()) {
            return Err(format!("interpolation must be one of {}, got '{i}'", INTERPOLATIONS.join(", ")));
        }
        m.interpolation = if i == "linear" { None } else { Some(i) };
    }
    mesh.attrs.shape_meta.retain(|x| x.name != name);
    if !m.is_default() {
        mesh.attrs.shape_meta.push(m);
    }
    Ok(())
}

/// Range Min / Max of a key's value (defaults 0 and 1).
pub fn range(m: &at::ShapeMeta) -> (f64, f64) {
    (m.slider_min.unwrap_or(0.0), m.slider_max.unwrap_or(1.0))
}

/// Per-vertex offset of the relative mix: the sum over the keys of
/// `clamp(value, Range Min, Range Max) x vertex-group weight x (key - its Relative To key)`,
/// muted keys left out (Blender's relative shape keys; Relative To defaults to the basis, a
/// missing vertex group counts as weight 1 as in Blender).
pub fn mix_offsets(mesh: &PolyMesh, values: &[(String, f64)]) -> Result<Vec<Vec3>, String> {
    let keys = shape_keys(mesh);
    let mut out = vec![Vec3::ZERO; mesh.verts.len()];
    for (name, v) in values {
        let Some((_, offs)) = keys.iter().find(|(n, _)| n == name) else {
            return Err(no_key(&keys, name));
        };
        if !v.is_finite() {
            return Err(format!("shape key value for '{name}' must be finite"));
        }
        let m = meta(mesh, name);
        if m.mute {
            continue;
        }
        let (lo, hi) = range(&m);
        let v = v.clamp(lo, hi);
        for (p, d) in out.iter_mut().zip(effect(mesh, &keys, &m, offs)) {
            *p += d * v;
        }
    }
    Ok(out)
}

/// What a key adds to every vertex at value 1: its offset from its Relative To key, by the weight
/// of its vertex group.
fn effect(mesh: &PolyMesh, keys: &[(String, Vec<Vec3>)], m: &at::ShapeMeta, offs: &[Vec3]) -> Vec<Vec3> {
    let w = m.vgroup.as_deref().and_then(|g| at::point_weights(mesh, g));
    let rel = m.relative_to.as_ref().and_then(|r| keys.iter().find(|(n, _)| n == r).map(|(_, o)| o));
    let one = |i: usize, o: Vec3| rel.map_or(o, |r| o - r[i]) * w.as_ref().map_or(1.0, |w| w[i].clamp(0.0, 1.0));
    offs.iter().enumerate().map(|(i, o)| one(i, *o)).collect()
}

/// A key as files hold it: what it adds at value 1.
pub struct KeyShape {
    pub name: String,
    /// Per vertex.
    pub offsets: Vec<Vec3>,
    /// Change of the shading normal per corner, faces in order.
    pub normals: Vec<Vec3>,
}

/// The names of the keys that files hold: all but the muted ones.
pub fn live_keys(mesh: &PolyMesh) -> Vec<String> {
    shape_keys(mesh).into_iter().map(|k| k.0).filter(|n| !meta(mesh, n).mute).collect()
}

/// The keys as files hold them, for the corner normals the mesh is written with (none: the
/// change of the normals is left out).
pub fn key_shapes(mesh: &PolyMesh, normals: &[Vec<Vec3>]) -> Vec<KeyShape> {
    let keys = shape_keys(mesh);
    if keys.is_empty() {
        return Vec::new();
    }
    // Corners that shade as one at rest stay one, however far a key bends the edge between them:
    // a normal that jumped to another group of faces would flash as the value grows.
    let (off, n) = crate::normals::corner_offsets(mesh);
    let fan: Vec<usize> = match mesh.smooth_angle_deg {
        Some(a) => crate::normals::corner_fans(mesh, Some(a), &crate::marks::edge_marks(mesh, crate::marks::EdgeMark::Sharp)).0,
        None => (0..n).collect(),
    };
    let shaded = |m: &PolyMesh| -> Vec<Vec3> {
        let mut sum = vec![Vec3::ZERO; n];
        for (fi, f) in m.faces.iter().enumerate() {
            let nf = m.face_normal(fi);
            if nf.len_sq() <= 1e-18 {
                continue;
            }
            let area = if m.weighted_normals { m.face_area(fi) } else { 1.0 };
            for ci in 0..f.verts.len() {
                sum[fan[off[fi] + ci]] += nf.normalized() * (area * crate::normals::corner_angle(m, fi, ci));
            }
        }
        sum.into_iter().map(|s| if s.len_sq() > 1e-30 { s.normalized() } else { Vec3::ZERO }).collect()
    };
    let rest = shaded(mesh);
    let mut bent = mesh.clone();
    let mut out = Vec::new();
    for (name, offs) in &keys {
        let m = meta(mesh, name);
        if m.mute {
            continue;
        }
        let offsets = effect(mesh, &keys, &m, offs);
        if normals.is_empty() {
            out.push(KeyShape { name: name.clone(), offsets, normals: Vec::new() });
            continue;
        }
        for (v, (p, d)) in bent.verts.iter_mut().zip(mesh.verts.iter().zip(&offsets)) {
            *v = *p + *d;
        }
        let now = shaded(&bent);
        let mut turned = vec![Vec3::ZERO; n];
        for (from, normals) in off.iter().zip(normals) {
            for (ci, &at_rest) in normals.iter().enumerate() {
                let i = from + ci;
                let by = now[fan[i]] - rest[fan[i]];
                let new = at_rest + by;
                if by.len_sq() > 1e-12 && new.len_sq() > 1e-12 {
                    turned[i] = new.normalized() - at_rest;
                }
            }
        }
        out.push(KeyShape { name: name.clone(), offsets, normals: turned });
    }
    out
}

/// The shapes that a simplified copy of the mesh must hold up in: its keys at full, as every
/// vertex's way there. Keys that move different vertices share one.
pub fn full_shapes(mesh: &PolyMesh) -> Vec<Vec<Vec3>> {
    let keys = shape_keys(mesh);
    let mut out: Vec<Vec<Vec3>> = Vec::new();
    for (name, offs) in &keys {
        let m = meta(mesh, name);
        if m.mute {
            continue;
        }
        let d = effect(mesh, &keys, &m, offs);
        match out.iter_mut().find(|o| o.iter().zip(&d).all(|(a, b)| *a == Vec3::ZERO || *b == Vec3::ZERO)) {
            Some(o) => o.iter_mut().zip(&d).for_each(|(a, b)| *a += *b),
            None => out.push(d),
        }
    }
    out
}

/// Give `low` the keys of `high`, read at the nearest point of its surface: a simplified copy then
/// changes its shape like the original.
pub fn carry(low: &mut PolyMesh, high: &PolyMesh) -> Result<(), String> {
    let keys = shape_keys(high);
    if keys.is_empty() {
        return Ok(());
    }
    let from = crate::armature::nearest_corners(low, high);
    for (name, offs) in &keys {
        let m = meta(high, name);
        if m.mute {
            continue;
        }
        let d = effect(high, &keys, &m, offs);
        let own: Vec<Vec3> = from.iter().map(|f| f.iter().flatten().fold(Vec3::ZERO, |s, &(v, w)| s + d[v] * w)).collect();
        set_shape_key(low, name, &own)?;
        keep_range(low, name, &m)?;
    }
    Ok(())
}

/// Give `out`, made of the points `old` of `from`, the keys of `from`.
pub(crate) fn pick(out: &mut PolyMesh, from: &PolyMesh, old: &[usize]) -> Result<(), String> {
    let keys = shape_keys(from);
    for (name, offs) in &keys {
        let m = meta(from, name);
        if m.mute {
            continue;
        }
        let d = effect(from, &keys, &m, offs);
        set_shape_key(out, name, &old.iter().map(|&v| d[v]).collect::<Vec<_>>())?;
        keep_range(out, name, &m)?;
    }
    Ok(())
}

fn keep_range(mesh: &mut PolyMesh, name: &str, m: &at::ShapeMeta) -> Result<(), String> {
    if range(m) == (0.0, 1.0) {
        return Ok(());
    }
    edit_meta(mesh, name, &MetaEdit { slider_min: m.slider_min, slider_max: m.slider_max, ..Default::default() })
}

/// `out` was made by appending `parts` in this order: give it their keys. Keys of one name become
/// one, so lashes and lids close together. Returns the number of keys.
pub fn join(out: &mut PolyMesh, parts: &[&PolyMesh]) -> Result<usize, String> {
    let mut names: Vec<(String, at::ShapeMeta)> = Vec::new();
    for m in parts {
        for (n, _) in shape_keys(m) {
            if !names.iter().any(|x| x.0 == n) {
                names.push((n.clone(), meta(m, &n)));
            }
        }
    }
    for (name, m) in &names {
        let mut all = Vec::with_capacity(out.verts.len());
        for p in parts {
            all.extend(shape_keys(p).into_iter().find(|k| k.0 == *name).map_or_else(|| vec![Vec3::ZERO; p.verts.len()], |k| k.1));
        }
        set_shape_key(out, name, &all)?;
        keep_range(out, name, m)?;
    }
    Ok(names.len())
}

/// Evaluate shape keys: every vertex moves by [`mix_offsets`]. The keys stay stored, relative to
/// the new positions' basis (so mixing again adds up as in Blender's "New Shape from Mix"
/// followed by applying).
pub fn mix(mesh: &PolyMesh, values: &[(String, f64)]) -> Result<PolyMesh, String> {
    let d = mix_offsets(mesh, values)?;
    let mut out = mesh.clone();
    for (p, d) in out.verts.iter_mut().zip(&d) {
        *p += *d;
    }
    Ok(out)
}

/// The word for the model as it is, among poses. A shape key of that name comes first.
pub const REST: &str = "rest";

/// The part in each shape of `ao_pose=`; `None` for [`REST`].
pub fn in_shapes(mesh: &PolyMesh, list: &[String]) -> Result<Vec<Option<PolyMesh>>, String> {
    list.iter().map(|w| if w == REST && !live_keys(mesh).contains(w) { Ok(None) } else { in_shape(mesh, w).map(Some) }).collect()
}

/// The part in the shape that `jawOpen` (at full) or `jawOpen:0.6` names.
pub fn in_shape(mesh: &PolyMesh, what: &str) -> Result<PolyMesh, String> {
    let (name, value) = match what.rsplit_once(':') {
        None => (what, None),
        Some((n, v)) => (n, Some(v.trim().parse::<f64>().map_err(|_| format!("write the value as a number, as in {n}:0.5"))?)),
    };
    at_value(mesh, name, value)
}

/// The part with one key at a value, at full when none is given.
pub fn at_value(mesh: &PolyMesh, name: &str, value: Option<f64>) -> Result<PolyMesh, String> {
    mix(mesh, &[(name.to_string(), value.unwrap_or(1.0))])
}

/// Frame of every key for absolute evaluation, basis first at 0: a key's own `frame`, else 10 x
/// its position (Blender's default spacing). Returns `(name, frame)`, basis named `""`.
pub fn frames(mesh: &PolyMesh) -> Vec<(String, f64)> {
    let mut out = vec![(String::new(), 0.0)];
    for (i, (n, _)) in shape_keys(mesh).into_iter().enumerate() {
        let f = meta(mesh, &n).frame.unwrap_or(10.0 * (i + 1) as f64);
        out.push((n, f));
    }
    out
}

/// Blender's `key_curve_position_weights`: the weights of the four keys around a segment at
/// `t` in 0..1 of it.
fn curve_weights(t: f64, ty: &str) -> [f64; 4] {
    let (t2, t3) = (t * t, t * t * t);
    match ty {
        "cardinal" | "catmull_rom" => {
            let fc = if ty == "cardinal" { 0.71 } else { 0.5 };
            [
                -fc * t3 + 2.0 * fc * t2 - fc * t,
                (2.0 - fc) * t3 + (fc - 3.0) * t2 + 1.0,
                (fc - 2.0) * t3 + (3.0 - 2.0 * fc) * t2 + fc * t,
                fc * t3 - fc * t2,
            ]
        }
        "bspline" => [
            -t3 / 6.0 + t2 / 2.0 - t / 2.0 + 1.0 / 6.0,
            t3 / 2.0 - t2 + 2.0 / 3.0,
            -t3 / 2.0 + t2 / 2.0 + t / 2.0 + 1.0 / 6.0,
            t3 / 6.0,
        ],
        _ => [0.0, 1.0 - t, t, 0.0],
    }
}

/// Blender's absolute keys (Relative off): the keys sorted by frame (basis at 0), the time
/// clamped to the first and last frame, and the shape at `time` blended from the four keys
/// around the segment that holds it (the first and last key repeated at the ends) with each
/// key's interpolation (`default_interp` for the basis and keys without their own; when the two
/// keys of the segment differ, the weights of both types are blended along the segment).
pub fn mix_absolute_with(mesh: &PolyMesh, time: f64, default_interp: &str) -> Result<PolyMesh, String> {
    if !time.is_finite() {
        return Err("time must be finite".into());
    }
    if !INTERPOLATIONS.contains(&default_interp) {
        return Err(format!("interpolation must be one of {}, got '{default_interp}'", INTERPOLATIONS.join(", ")));
    }
    let keys = shape_keys(mesh);
    if keys.is_empty() {
        return Err("the part has no shape keys".into());
    }
    let zero = vec![Vec3::ZERO; mesh.verts.len()];
    let mut fr: Vec<(f64, &Vec<Vec3>, String)> = vec![(0.0, &zero, default_interp.to_string())];
    for ((name, f), (_, offs)) in frames(mesh).into_iter().skip(1).zip(keys.iter()) {
        let ty = meta(mesh, &name).interpolation.unwrap_or_else(|| default_interp.to_string());
        fr.push((f, offs, ty));
    }
    fr.sort_by(|a, b| a.0.total_cmp(&b.0));
    let n = fr.len();
    let fac = time.clamp(fr[0].0, fr[n - 1].0);
    // The segment [j, j + 1] whose end is the first at or after the time (Blender's `setkeys`).
    let j = (0..n - 1).find(|&j| fr[j + 1].0 >= fac).unwrap_or(n - 2);
    let k = [j.saturating_sub(1), j, j + 1, (j + 2).min(n - 1)];
    let ofs = fr[k[2]].0 - fr[k[1]].0;
    let w: [f64; 4] = if ofs == 0.0 && fr[k[2]].0 == fr[k[3]].0 {
        [0.0, 0.0, 1.0, 0.0]
    } else {
        let u = (fac - fr[k[1]].0) / if ofs == 0.0 { 1.0 } else { ofs };
        let a = curve_weights(u, &fr[k[1]].2);
        if fr[k[1]].2 != fr[k[2]].2 {
            let b = curve_weights(u, &fr[k[2]].2);
            [0, 1, 2, 3].map(|i| (1.0 - u) * a[i] + u * b[i])
        } else {
            a
        }
    };
    let mut out = mesh.clone();
    for (i, p) in out.verts.iter_mut().enumerate() {
        let mut d = Vec3::ZERO;
        for (q, &ki) in k.iter().enumerate() {
            d += fr[ki].1[i] * w[q];
        }
        *p += d;
    }
    Ok(out)
}

/// [`mix_absolute_with`] with linear interpolation for keys without their own.
pub fn mix_absolute(mesh: &PolyMesh, time: f64) -> Result<PolyMesh, String> {
    mix_absolute_with(mesh, time, "linear")
}

/// Keys whose Relative To chain passes through `name` (Blender's dependent keys: they move with
/// an edit of `name`).
fn dependents(mesh: &PolyMesh, keys: &[(String, Vec<Vec3>)], name: &str) -> Vec<usize> {
    (0..keys.len())
        .filter(|&i| {
            let mut cur = meta(mesh, &keys[i].0).relative_to;
            let mut steps = 0;
            while let Some(c) = cur {
                if c == name {
                    return true;
                }
                steps += 1;
                if steps > keys.len() {
                    break;
                }
                cur = meta(mesh, &c).relative_to;
            }
            false
        })
        .collect()
}

fn write_offsets(mesh: &mut PolyMesh, keys: &[(String, Vec<Vec3>)]) -> Result<(), String> {
    for (n, o) in keys {
        let li = at::ensure_layer(mesh, n, Domain::Point, AttrType::Vec3, Role::ShapeKey)?;
        let l = &mut mesh.attrs.layers[li];
        for (i, o) in o.iter().enumerate() {
            l.data[i * 3] = o.x as f32;
            l.data[i * 3 + 1] = o.y as f32;
            l.data[i * 3 + 2] = o.z as f32;
        }
    }
    Ok(())
}

/// Blender's Blend from Shape on the vertices `sel` (`None` = all) of the basis, or of the key
/// `into`: `add` moves them by `blend x (source - its Relative To key)`, otherwise towards the
/// source by `blend`. As in Blender's edit mode, the keys that depend on the edited one (every
/// key for the basis) move with it.
pub fn blend_from(mesh: &PolyMesh, source: &str, blend: f64, add: bool, sel: Option<&[bool]>, into: Option<&str>) -> Result<PolyMesh, String> {
    if !blend.is_finite() {
        return Err("blend must be finite".into());
    }
    let mut keys = shape_keys(mesh);
    let Some(si) = keys.iter().position(|(n, _)| n == source) else {
        return Err(no_key(&keys, source));
    };
    let ti = match into {
        None => None,
        Some(t) => Some(keys.iter().position(|(n, _)| n == t).ok_or_else(|| format!("into: {}", no_key(&keys, t)))?),
    };
    let rel = meta(mesh, source).relative_to.and_then(|r| keys.iter().position(|(n, _)| *n == r));
    let nv = mesh.verts.len();
    let off = |keys: &[(String, Vec<Vec3>)], k: Option<usize>, i: usize| k.map_or(Vec3::ZERO, |k| keys[k].1[i]);
    let disp: Vec<Vec3> = (0..nv)
        .map(|i| {
            if sel.is_some_and(|s| !s[i]) {
                return Vec3::ZERO;
            }
            let src = keys[si].1[i];
            let base = if add { off(&keys, rel, i) } else { off(&keys, ti, i) };
            (src - base) * blend
        })
        .collect();
    let mut out = mesh.clone();
    match ti {
        None => {
            // The basis moves; offsets from it stay, so every key moves along.
            for (p, d) in out.verts.iter_mut().zip(&disp) {
                *p += *d;
            }
        }
        Some(t) => {
            let name = keys[t].0.clone();
            let mut moved = dependents(mesh, &keys, &name);
            moved.push(t);
            for k in moved {
                for (o, d) in keys[k].1.iter_mut().zip(&disp) {
                    *o += *d;
                }
            }
            write_offsets(&mut out, &keys)?;
        }
    }
    Ok(out)
}

/// Blender's Propagate to Shapes: the vertices `sel` (`None` = all) of every key and of the basis
/// take the position they have in `from` (`None` = the basis).
pub fn propagate(mesh: &PolyMesh, from: Option<&str>, sel: Option<&[bool]>) -> Result<PolyMesh, String> {
    let mut keys = shape_keys(mesh);
    if keys.is_empty() {
        return Err("the part has no shape keys".into());
    }
    let src: Option<Vec<Vec3>> = match from {
        None => None,
        Some(f) => Some(keys.iter().find(|(n, _)| n == f).ok_or_else(|| no_key(&keys, f))?.1.clone()),
    };
    let mut out = mesh.clone();
    for i in 0..mesh.verts.len() {
        if sel.is_some_and(|s| !s[i]) {
            continue;
        }
        if let Some(s) = &src {
            out.verts[i] += s[i];
        }
        for (_, o) in keys.iter_mut() {
            o[i] = Vec3::ZERO;
        }
    }
    write_offsets(&mut out, &keys)?;
    Ok(out)
}

/// Blender's Mirror Shape Key (X axis, by position): each vertex takes the key offset of its
/// mirror vertex across x = 0 with x negated (a vertex on the plane negates its own); vertices
/// without a mirror keep theirs. Returns the part and the number of unpaired vertices.
pub fn mirror_key(mesh: &PolyMesh, name: &str) -> Result<(PolyMesh, usize), String> {
    let mut keys = shape_keys(mesh);
    let Some(ki) = keys.iter().position(|(n, _)| n == name) else {
        return Err(no_key(&keys, name));
    };
    let bb = mesh.aabb();
    let map = crate::vgroups::mirror_map(mesh, 0, 1e-5 * (bb.max - bb.min).len().fmax(1e-12));
    let old = keys[ki].1.clone();
    let mut unpaired = 0;
    for (i, m) in map.iter().enumerate() {
        match m {
            Some(j) => {
                let o = old[*j];
                keys[ki].1[i] = Vec3::new(-o.x, o.y, o.z);
            }
            None => unpaired += 1,
        }
    }
    let mut out = mesh.clone();
    write_offsets(&mut out, &keys[ki..=ki])?;
    Ok((out, unpaired))
}

/// Blender's Move Shape Key: `to` is the new position of the key in the list (0 = first after
/// the basis; Top / Up / Down / Bottom map to 0, i - 1, i + 1, last). Keys without their own
/// `frame` take the frame of their new place.
pub fn move_key(mesh: &PolyMesh, name: &str, to: usize) -> Result<PolyMesh, String> {
    let keys = shape_keys(mesh);
    let Some(from) = keys.iter().position(|(n, _)| n == name) else {
        return Err(no_key(&keys, name));
    };
    let to = to.min(keys.len() - 1);
    let mut out = mesh.clone();
    let slots: Vec<usize> = out.attrs.layers.iter().enumerate().filter(|(_, l)| l.role == Role::ShapeKey).map(|(i, _)| i).collect();
    let mut order: Vec<at::Layer> = slots.iter().map(|&i| out.attrs.layers[i].clone()).collect();
    let l = order.remove(from);
    order.insert(to, l);
    for (s, l) in slots.into_iter().zip(order) {
        out.attrs.layers[s] = l;
    }
    Ok(out)
}

/// Shell (connected component over shared edges) of every face, numbered from 0 in face order.
pub fn face_shells(mesh: &PolyMesh) -> Vec<usize> {
    let n = mesh.faces.len();
    let mut by_edge: crate::hash::HashMap<(usize, usize), Vec<usize>> = crate::hash::HashMap::default();
    for (fi, f) in mesh.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            by_edge.entry(crate::mesh::edge_key(f.verts[i], f.verts[(i + 1) % k])).or_default().push(fi);
        }
    }
    let mut shell = vec![usize::MAX; n];
    let mut next = 0;
    for start in 0..n {
        if shell[start] != usize::MAX {
            continue;
        }
        let mut stack = vec![start];
        shell[start] = next;
        while let Some(fi) = stack.pop() {
            let f = &mesh.faces[fi];
            let k = f.verts.len();
            for i in 0..k {
                for &g in &by_edge[&crate::mesh::edge_key(f.verts[i], f.verts[(i + 1) % k])] {
                    if shell[g] == usize::MAX {
                        shell[g] = next;
                        stack.push(g);
                    }
                }
            }
        }
        next += 1;
    }
    shell
}
