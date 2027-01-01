//! Image textures of a [`crate::mesh::Material`], stored the way glTF 2.0 wants them.
//!
//! [`MaterialMaps`] holds one image per glTF slot: base colour (RGB sRGB, A opacity), metallic /
//! roughness (B / G), occlusion (R), normal (OpenGL, green up), emissive (sRGB) and clearcoat (R).
//! Separate metallic, roughness, AO and opacity images are packed into those slots once, when the
//! material is made ([`MapSources::build`]), so export, import and preview share one layout.
//! Images reach `.glb` unchanged (the original PNG / JPEG bytes) unless they had to be packed.

use crate::fmath::Fmath;
use crate::image::{decode_image, image_dimensions, RgbaImage};
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock, Weak};

/// Largest texture file read from disk or an asset.
pub const MAX_TEXTURE_BYTES: u64 = 64 * 1024 * 1024;
/// Largest texture side in pixels.
pub const MAX_TEXTURE_SIDE: usize = 8192;
/// Pixels of all decoded images alive in one scene (4 bytes each): 512 MB, or 128 MB where the
/// scene has no file access (server, WASM).
pub(crate) const MAX_LIVE_PIXELS: usize = 128 << 20;
pub(crate) const MAX_LIVE_PIXELS_SANDBOX: usize = 32 << 20;
/// Decoded images kept for reuse by later `mat()` calls.
const MAX_CACHED: usize = 64;

/// The pixels of an image that can be decoded.
pub(crate) fn importable_pixels(bytes: &[u8]) -> Option<usize> {
    image_dimensions(bytes).filter(|&(w, h)| w.max(h) <= MAX_TEXTURE_SIDE).map(|(w, h)| w * h)
}

/// One PNG or JPEG image.
pub struct Texture {
    pub name: String,
    pub mime: &'static str,
    /// The file as it is embedded in `.glb`.
    pub bytes: Vec<u8>,
    key: u64,
    /// Decoded pixels; `None` for an imported image Marmor cannot decode (progressive JPEG), which
    /// is still re-exported but not previewed.
    image: Option<RgbaImage>,
    /// Half-size reductions of `image` for the preview, made on first use.
    mips: OnceLock<Vec<RgbaImage>>,
}

impl std::fmt::Debug for Texture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (w, h) = self.size().unwrap_or((0, 0));
        write!(f, "Texture({} {} {w}x{h} {:016x})", self.name, self.mime, self.key)
    }
}

impl PartialEq for Texture {
    fn eq(&self, o: &Self) -> bool {
        std::ptr::eq(self, o) || (self.key == o.key && self.bytes == o.bytes)
    }
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

fn sniff(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        Some("image/jpeg")
    } else {
        None
    }
}

impl Texture {
    /// Decode `bytes`; an image Marmor cannot read is an error.
    pub fn decode(name: &str, bytes: Vec<u8>) -> Result<Self, String> {
        if let Some((w, h)) = image_dimensions(&bytes) {
            if w > MAX_TEXTURE_SIDE || h > MAX_TEXTURE_SIDE {
                return Err(format!("{w}x{h} px is larger than {MAX_TEXTURE_SIDE} px a side"));
            }
        }
        let img = decode_image(&bytes)?;
        let mime = sniff(&bytes).ok_or("expected PNG or JPEG")?;
        Ok(Self { name: name.into(), mime, key: fnv(&bytes), bytes, image: Some(img), mips: OnceLock::new() })
    }

    /// An image found inside an imported file: kept even when only its container is recognised, or
    /// when it is not to be decoded.
    pub fn imported(name: &str, bytes: Vec<u8>, decode: bool) -> Option<Self> {
        let mime = sniff(&bytes)?;
        let image = if decode { decode_image(&bytes).ok() } else { None };
        Some(Self { name: name.into(), mime, key: fnv(&bytes), bytes, image, mips: OnceLock::new() })
    }

    /// Encode pixels as a PNG texture (without an alpha channel when it is fully opaque).
    pub fn from_image(name: &str, img: RgbaImage) -> Self {
        let (w, h) = (img.width as u32, img.height as u32);
        let bytes = if img.has_transparency() {
            crate::render::encode_png_rgba(w, h, &img.rgba)
        } else {
            let rgb: Vec<u8> = img.rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
            crate::render::encode_png_rgb_bytes(w, h, &rgb)
        };
        Self { name: name.into(), mime: "image/png", key: fnv(&bytes), bytes, image: Some(img), mips: OnceLock::new() }
    }

    /// Encode a map of one value per pixel as a greyscale PNG texture.
    pub fn from_grey(name: &str, width: usize, height: usize, grey: &[u8]) -> Self {
        let bytes = crate::render::encode_png_grey(width as u32, height as u32, grey);
        let img = RgbaImage { width, height, rgba: grey.iter().flat_map(|&g| [g, g, g, 255]).collect() };
        Self { name: name.into(), mime: "image/png", key: fnv(&bytes), bytes, image: Some(img), mips: OnceLock::new() }
    }

    /// The same with 16 bits per pixel; pictures are drawn from the upper 8.
    pub fn from_grey16(name: &str, width: usize, height: usize, grey: &[u16]) -> Self {
        let bytes = crate::render::encode_png_grey16(width as u32, height as u32, grey);
        let img = RgbaImage { width, height, rgba: grey.iter().flat_map(|&g| { let v = (g >> 8) as u8; [v, v, v, 255] }).collect() };
        Self { name: name.into(), mime: "image/png", key: fnv(&bytes), bytes, image: Some(img), mips: OnceLock::new() }
    }

    /// Content hash.
    pub fn key(&self) -> u64 {
        self.key
    }

    pub fn image(&self) -> Option<&RgbaImage> {
        self.image.as_ref()
    }

    pub fn size(&self) -> Option<(usize, usize)> {
        self.image.as_ref().map(|i| (i.width, i.height))
    }

    fn level(&self, lod: usize) -> Option<&RgbaImage> {
        let base = self.image.as_ref()?;
        if lod == 0 {
            return Some(base);
        }
        let mips = self.mips.get_or_init(|| {
            let mut out: Vec<RgbaImage> = Vec::new();
            loop {
                let src = out.last().unwrap_or(base);
                if src.width == 1 && src.height == 1 {
                    return out;
                }
                let next = halve(src);
                out.push(next);
            }
        });
        Some(mips.get(lod - 1).or(mips.last()).unwrap_or(base))
    }

    /// Bilinear sample (0..1 per channel) at a UV with its origin at the bottom left; the image
    /// repeats. `lod` picks a half-size reduction (0 = full size). White when undecodable.
    pub fn sample(&self, uv: [f32; 2], lod: usize) -> [f32; 4] {
        let Some(img) = self.level(lod) else { return [1.0; 4] };
        bilinear(img, uv[0] * img.width as f32 - 0.5, (1.0 - uv[1]) * img.height as f32 - 0.5, true)
    }

    /// The colour over a patch of the UV square of size `area`, blended between the two nearest
    /// reductions, so that neighbouring triangles do not jump from sharp to soft.
    pub fn sample_patch(&self, uv: [f32; 2], area: f32) -> [f32; 4] {
        let Some((w, h)) = self.size() else { return [1.0; 4] };
        let mut texels = (area * (w * h) as f32).sqrt() / 1.2;
        let mut lod = 0;
        while texels >= 2.0 && lod < 16 {
            texels *= 0.5;
            lod += 1;
        }
        let a = self.sample(uv, lod);
        // From 1 to 2 texels on a straight line.
        let t = texels - 1.0;
        if t.is_nan() || t <= 0.0 {
            return a;
        }
        let b = self.sample(uv, lod + 1);
        std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t.clamp(0.0, 1.0))
    }

    /// [`Self::sample`] without repeating: past the border the edge pixels go on.
    pub fn sample_clamped(&self, uv: [f32; 2], lod: usize) -> [f32; 4] {
        let Some(img) = self.level(lod) else { return [1.0; 4] };
        bilinear(img, uv[0] * img.width as f32 - 0.5, (1.0 - uv[1]) * img.height as f32 - 0.5, false)
    }
}

/// `img` at pixel position `(x, y)` (pixel centres at whole numbers), repeating or clamped.
fn bilinear(img: &RgbaImage, x: f32, y: f32, repeat: bool) -> [f32; 4] {
    let (x, y) = if x.is_finite() && y.is_finite() { (x, y) } else { (0.0, 0.0) };
    let (fx, fy) = (x.floor(), y.floor());
    let at = |v: f32, d: i64, n: usize| -> usize {
        let i = v as i64 + d;
        (if repeat { i.rem_euclid(n as i64) } else { i.clamp(0, n as i64 - 1) }) as usize
    };
    let (x0, x1) = (at(fx, 0, img.width), at(fx, 1, img.width));
    let (y0, y1) = (at(fy, 0, img.height), at(fy, 1, img.height));
    let (tx, ty) = (x - fx, y - fy);
    let (a, b, c, d) = (img.get(x0, y0), img.get(x1, y0), img.get(x0, y1), img.get(x1, y1));
    std::array::from_fn(|k| {
        let top = a[k] as f32 * (1.0 - tx) + b[k] as f32 * tx;
        let bot = c[k] as f32 * (1.0 - tx) + d[k] as f32 * tx;
        (top * (1.0 - ty) + bot * ty) / 255.0
    })
}

fn halve(src: &RgbaImage) -> RgbaImage {
    let (w, h) = ((src.width / 2).max(1), (src.height / 2).max(1));
    let mut out = RgbaImage::new(w, h, [0; 4]);
    for y in 0..h {
        for x in 0..w {
            let (x1, y1) = ((2 * x + 1).min(src.width - 1), (2 * y + 1).min(src.height - 1));
            let px = [src.get(2 * x, 2 * y), src.get(x1, 2 * y), src.get(2 * x, y1), src.get(x1, y1)];
            for k in 0..4 {
                let sum: u32 = px.iter().map(|p| p[k] as u32).sum();
                out.rgba[(y * w + x) * 4 + k] = ((sum + 2) / 4) as u8;
            }
        }
    }
    out
}

/// How the alpha of a textured material is used (glTF `alphaMode`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AlphaMode {
    Opaque,
    /// Cut out where alpha is below the cutoff.
    Mask(f32),
    Blend,
}

/// Placement of the images on the UV map: `uv' = offset + rotate(scale * uv)`, the UV origin at
/// the bottom left and the rotation counter-clockwise in degrees (Blender's Mapping node).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UvTransform {
    pub scale: [f32; 2],
    pub offset: [f32; 2],
    pub rotate_deg: f32,
}

impl Default for UvTransform {
    fn default() -> Self {
        Self { scale: [1.0, 1.0], offset: [0.0, 0.0], rotate_deg: 0.0 }
    }
}

impl UvTransform {
    pub fn is_identity(&self) -> bool {
        *self == Self::default()
    }

    fn sin_cos(&self) -> (f64, f64) {
        let a = (self.rotate_deg as f64).to_radians();
        (a.fsin(), a.fcos())
    }

    pub fn apply(&self, uv: [f32; 2]) -> [f32; 2] {
        if self.is_identity() {
            return uv;
        }
        let (s, c) = self.sin_cos();
        let (u, v) = ((uv[0] * self.scale[0]) as f64, (uv[1] * self.scale[1]) as f64);
        [(c * u - s * v) as f32 + self.offset[0], (s * u + c * v) as f32 + self.offset[1]]
    }

    /// `KHR_texture_transform` for glTF's top-left UV origin (`v_gltf = 1 - v`).
    pub fn to_gltf(&self) -> serde_json::Value {
        let (s, c) = self.sin_cos();
        let sy = self.scale[1] as f64;
        let off = [self.offset[0] as f64 - s * sy, 1.0 - self.offset[1] as f64 - c * sy];
        serde_json::json!({
            "offset": off.map(|x| x as f32 + 0.0),
            "rotation": (self.rotate_deg as f64).to_radians() as f32,
            "scale": self.scale,
        })
    }

    /// Inverse of [`Self::to_gltf`].
    pub fn from_gltf(v: &serde_json::Value) -> Self {
        let pair = |key: &str, d: f64| -> [f64; 2] {
            let a = v.get(key).and_then(|a| a.as_array());
            std::array::from_fn(|i| a.and_then(|a| a.get(i)).and_then(|x| x.as_f64()).unwrap_or(d))
        };
        let (off, scale) = (pair("offset", 0.0), pair("scale", 1.0));
        let rad = v.get("rotation").and_then(|x| x.as_f64()).unwrap_or(0.0);
        let (s, c) = (rad.fsin(), rad.fcos());
        Self {
            scale: scale.map(|x| x as f32),
            offset: [(off[0] + s * scale[1]) as f32, (1.0 - off[1] - c * scale[1]) as f32],
            rotate_deg: rad.to_degrees() as f32,
        }
    }
}

/// What light does on a surface beyond colour, metal and roughness. The names and units are those of
/// the glTF material extensions (`KHR_materials_sheen`, `_anisotropy`, `_iridescence`, `_volume`,
/// `_specular`, `_dispersion`); the defaults switch each of them off.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Finish {
    /// Linear RGB of the soft rim that cloth and dust show.
    pub sheen: [f32; 3],
    pub sheen_roughness: f32,
    /// Highlights drawn out along the brushing, 0..1.
    pub anisotropy: f32,
    /// Direction of the brushing in degrees from the U axis.
    pub anisotropy_turn: f32,
    /// Colour that shifts with the angle, as on beetles, oil and soap, 0..1.
    pub iridescence: f32,
    pub iridescence_ior: f32,
    /// Thickness of the film in nanometres.
    pub iridescence_thickness: f32,
    /// How deep a see-through body is, in model units (0: a thin wall).
    pub thickness: f32,
    /// Linear RGB of white light after `tint_distance` inside the body (0: never tinted).
    pub tint: [f32; 3],
    pub tint_distance: f32,
    /// Strength and colour of the plain reflection of a non-metal.
    pub specular: f32,
    pub specular_color: [f32; 3],
    /// Rainbow edges in clear bodies; diamond 0.36.
    pub dispersion: f32,
}

impl Default for Finish {
    fn default() -> Self {
        Self {
            sheen: [0.0; 3],
            sheen_roughness: 0.0,
            anisotropy: 0.0,
            anisotropy_turn: 0.0,
            iridescence: 0.0,
            iridescence_ior: 1.3,
            iridescence_thickness: 400.0,
            thickness: 0.0,
            tint: [1.0; 3],
            tint_distance: 0.0,
            specular: 1.0,
            specular_color: [1.0; 3],
            dispersion: 0.0,
        }
    }
}

impl Finish {
    pub fn is_plain(&self) -> bool {
        *self == Self::default()
    }

    pub fn has_sheen(&self) -> bool {
        self.sheen.iter().any(|v| *v > 1e-4)
    }
}

/// Where a [`Detail`] lies, by the baked colour under it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Over {
    All,
    /// Where green is stronger than red: moss, grass, lichen.
    Green,
    NotGreen,
}

impl Over {
    /// Share of the detail on the baked colour `c` (as stored in the image).
    pub fn weight(self, c: [f32; 3]) -> f32 {
        let t = ((c[1] - c[0]) / 0.06).clamp(0.0, 1.0);
        let green = t * t * (3.0 - 2.0 * t);
        match self {
            Self::All => 1.0,
            Self::Green => green,
            Self::NotGreen => 1.0 - green,
        }
    }

    /// How clearly the baked colour `c` belongs to the place: 0 on the border, larger inside.
    fn inside(self, c: [f32; 3]) -> f32 {
        match self {
            Self::All => 1.0,
            Self::Green => c[1] - c[0],
            Self::NotGreen => c[0] - c[1],
        }
    }
}

/// A [`Detail`] that lies on top like a patch of moss or snow, with a sharp edge, instead of
/// changing what is under it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Patch {
    /// Linear colour; the detail's own colour picture still works on it as a factor.
    pub color: [f32; 3],
    /// How far the height picture (blue of the surface) pushes the edge in and out.
    pub ragged: f32,
    /// Thickness of the rim as a share of one repeat.
    pub lift: f32,
}

/// Width of the raised rim, in the units of [`Over::inside`].
const RIM: f32 = 0.09;

impl Patch {
    /// Where the baked colour is `c` and the height picture `h`: share covered, shadow on what
    /// lies beside the patch (1 = none), and how much of its rim is here.
    pub fn at(&self, over: Over, c: [f32; 3], h: f32) -> (f32, f32, f32) {
        let step = |a: f32, b: f32, v: f32| {
            let t = ((v - a) / (b - a)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        // The border lies a little outside, so that the patch hides the soft edge of the baked colour.
        let f = over.inside(c) - 0.03 + self.ragged * (h - 0.5);
        (step(-0.006, 0.006, f), 1.0 - 0.6 * step(-0.07, 0.0, f), 1.0 - step(0.0, RIM, f))
    }

    /// Tilt of the rim for the slope of the height picture over one repeat.
    pub fn slope(&self, rim: f32, by_uv: f32) -> f32 {
        (-by_uv * self.lift * self.ragged / RIM * rim).clamp(-2.0, 2.0)
    }

    /// Colour of the patch over the baked colour `under` (stored) and `base` (linear): its own at the rim, more of the baked one inside.
    pub fn tint(&self, over: Over, under: [f32; 3], base: [f32; 3]) -> [f32; 3] {
        let k = 0.6 * ((over.inside(under) - 0.05) / 0.12).clamp(0.0, 1.0);
        std::array::from_fn(|i| self.color[i] + (base[i] - self.color[i]) * k)
    }
}

/// Small textures that repeat on the second UV map over the baked ones, as an engine's detail maps:
/// a model many metres high has too few baked pixels per metre for a near look. glTF has no slot for
/// them, so they only show in photos; the engine lays them itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Detail {
    /// Factor on the colour, 0.5 = unchanged.
    pub color: Option<Arc<Texture>>,
    pub normal: Option<Arc<Texture>>,
    /// Red: shade. Green: factor on the roughness, 0.5 = unchanged. Blue: height, for the engine.
    pub surface: Option<Arc<Texture>>,
    pub over: Over,
    pub strength: f32,
    pub patch: Option<Patch>,
}

/// Textures and the properties that only matter with them (plus clearcoat). See the module docs
/// for the channel layout. The material's scalar values multiply the images, as in glTF.
#[derive(Debug, Clone, PartialEq)]
pub struct MaterialMaps {
    pub base_color: Option<Arc<Texture>>,
    pub metallic_roughness: Option<Arc<Texture>>,
    pub occlusion: Option<Arc<Texture>>,
    /// The occlusion image is laid out on the second UV map (one map for the whole model, see
    /// [`crate::bake::ao`]); `uv` does not apply to it.
    pub occlusion_uv2: bool,
    pub normal: Option<Arc<Texture>>,
    pub emissive: Option<Arc<Texture>>,
    pub clearcoat_map: Option<Arc<Texture>>,
    /// Green channel: roughness of the clear coat.
    pub clearcoat_roughness_map: Option<Arc<Texture>>,
    /// Colour (sRGB) and, in alpha, roughness of the sheen.
    pub sheen_map: Option<Arc<Texture>>,
    /// Red channel: strength of the iridescence.
    pub iridescence_map: Option<Arc<Texture>>,
    /// Red channel: how much of the material's transmission is left (paint on glass lets none through).
    pub transmission_map: Option<Arc<Texture>>,
    pub finish: Finish,
    pub normal_strength: f32,
    pub ao_strength: f32,
    pub clearcoat: f32,
    pub clearcoat_roughness: f32,
    pub alpha: AlphaMode,
    pub uv: UvTransform,
    /// The images belong to a sheet that many surfaces share (tiles, trims), so a bake leaves the
    /// faces that wear it alone.
    pub shared: bool,
    /// Baked data maps that glTF has no slot for (height, curvature, thickness, ...), written by the
    /// texture export only.
    pub extra: Vec<(String, Arc<Texture>)>,
    /// See [`Detail`]; not part of [`Self::textures`], because no file carries them.
    pub detail: Vec<Detail>,
}

impl Default for MaterialMaps {
    fn default() -> Self {
        Self {
            base_color: None,
            metallic_roughness: None,
            occlusion: None,
            occlusion_uv2: false,
            normal: None,
            emissive: None,
            clearcoat_map: None,
            clearcoat_roughness_map: None,
            sheen_map: None,
            iridescence_map: None,
            transmission_map: None,
            finish: Finish::default(),
            normal_strength: 1.0,
            ao_strength: 1.0,
            clearcoat: 0.0,
            clearcoat_roughness: 0.0,
            alpha: AlphaMode::Opaque,
            uv: UvTransform::default(),
            shared: false,
            extra: Vec::new(),
            detail: Vec::new(),
        }
    }
}

impl MaterialMaps {
    pub fn textures(&self) -> impl Iterator<Item = &Arc<Texture>> {
        [
            &self.base_color, &self.metallic_roughness, &self.occlusion, &self.normal, &self.emissive, &self.clearcoat_map, &self.clearcoat_roughness_map, &self.sheen_map,
            &self.iridescence_map, &self.transmission_map,
        ]
        .into_iter()
        .flatten()
    }

    /// True when any image is set, so the faces need UVs.
    pub fn has_textures(&self) -> bool {
        self.textures().next().is_some()
    }

    /// The colour image darkened where the occlusion image (on the same UVs) is dark. `None` when
    /// that image is white all over or cannot be read.
    pub(crate) fn colour_with_cavities(&self) -> Option<Texture> {
        let ao = self.occlusion.as_ref()?.image()?;
        if ao.rgba.chunks_exact(4).all(|p| p[0] >= 250) {
            return None;
        }
        let base = match &self.base_color {
            Some(t) => Some(t.image()?),
            None => None,
        };
        // Light is multiplied, so the display value takes the 2.2th root.
        let dim: [f32; 256] = std::array::from_fn(|i| (1.0 - self.ao_strength * (1.0 - i as f32 / 255.0)).clamp(0.0, 1.0).fpowf(1.0 / 2.2));
        let (w, h) = common_size(&[base, Some(ao)]);
        let img = compose(w, h, |x, y| {
            let c = base.map_or([255; 4], |i| pixel_at(i, x, y, w, h));
            let k = dim[red_at(Some(ao), x, y, w, h) as usize];
            [0, 1, 2, 3].map(|i| if i == 3 { c[3] } else { (c[i] as f32 * k).round() as u8 })
        });
        Some(Texture::from_image(self.base_color.as_ref().map_or("cavities", |t| &t.name), img))
    }

    /// For formats without transmission: the colour image, less opaque where light passes through.
    /// `None` when no image tells where that is.
    pub(crate) fn colour_with_clear_places(&self, transmission: f32) -> Option<Texture> {
        let (base, clear) = (self.base_color.as_ref()?, self.transmission_map.as_ref()?.image()?);
        let image = base.image()?;
        let (w, h) = common_size(&[Some(image), Some(clear)]);
        let img = compose(w, h, |x, y| {
            let c = pixel_at(image, x, y, w, h);
            let left = 1.0 - transmission * f32::from(red_at(Some(clear), x, y, w, h)) / 255.0;
            [c[0], c[1], c[2], (f32::from(c[3]) * left.clamp(0.1, 1.0)).round() as u8]
        });
        Some(Texture::from_image(&base.name, img))
    }

    /// Content key: equal maps give equal keys.
    pub fn key(&self) -> String {
        format!("{self:?}")
    }
}

/// Images as an author has them; [`Self::build`] packs them into glTF's slots.
#[derive(Default)]
pub struct MapSources {
    pub color: Option<Arc<Texture>>,
    /// Red channel = opacity, multiplied into the base colour image's alpha.
    pub opacity: Option<Arc<Texture>>,
    /// Red channel each.
    pub metallic: Option<Arc<Texture>>,
    pub roughness: Option<Arc<Texture>>,
    pub ao: Option<Arc<Texture>>,
    /// Occlusion, roughness, metallic in R, G, B (instead of the three above).
    pub orm: Option<Arc<Texture>>,
    pub normal: Option<Arc<Texture>>,
    /// The normal map is DirectX style (green down) and is flipped.
    pub normal_directx: bool,
    pub emissive: Option<Arc<Texture>>,
    pub clearcoat: Option<Arc<Texture>>,
}

/// Red channel of `t` at pixel `(x, y)` of a `w x h` raster (`255` without an image).
fn red_at(t: Option<&RgbaImage>, x: usize, y: usize, w: usize, h: usize) -> u8 {
    t.map_or(255, |i| pixel_at(i, x, y, w, h)[0])
}

fn pixel_at(i: &RgbaImage, x: usize, y: usize, w: usize, h: usize) -> [u8; 4] {
    if (i.width, i.height) == (w, h) {
        return i.get(x, y);
    }
    let px = (x as f32 + 0.5) * i.width as f32 / w as f32 - 0.5;
    let py = (y as f32 + 0.5) * i.height as f32 / h as f32 - 0.5;
    bilinear(i, px, py, false).map(|c| (c * 255.0).round() as u8)
}

fn common_size(imgs: &[Option<&RgbaImage>]) -> (usize, usize) {
    let it = || imgs.iter().flatten();
    (it().map(|i| i.width).max().unwrap_or(1), it().map(|i| i.height).max().unwrap_or(1))
}

fn compose(w: usize, h: usize, px: impl Fn(usize, usize) -> [u8; 4]) -> RgbaImage {
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            rgba.extend_from_slice(&px(x, y));
        }
    }
    RgbaImage { width: w, height: h, rgba }
}

impl MapSources {
    /// Pack into glTF slots; images of different sizes are resampled to the largest. Packed images
    /// are kept in `cache`, so a material used on many parts is packed once. They are called after the
    /// material `name` (`arm_orm`).
    pub fn build(self, name: &str, cache: &mut TextureCache) -> Result<MaterialMaps, String> {
        if self.orm.is_some() && (self.metallic.is_some() || self.roughness.is_some() || self.ao.is_some()) {
            return Err("orm_map already holds AO, roughness and metallic; drop ao_map, roughness_map and metallic_map".into());
        }
        let img = |t: &Option<Arc<Texture>>| t.clone();
        let key = |t: &Option<Arc<Texture>>| t.as_ref().map_or(0, |t| t.key());
        let (metallic_roughness, occlusion) = if let Some(orm) = &self.orm {
            (Some(Arc::clone(orm)), Some(Arc::clone(orm)))
        } else if self.metallic.is_some() || self.roughness.is_some() {
            let (ao, r, m) = (img(&self.ao), img(&self.roughness), img(&self.metallic));
            let id = format!("orm:{:x}:{:x}:{:x}", key(&ao), key(&r), key(&m));
            let t = cache.derive(id, || {
                let (ao, r, m) = (ao.as_ref().and_then(|t| t.image()), r.as_ref().and_then(|t| t.image()), m.as_ref().and_then(|t| t.image()));
                let (w, h) = common_size(&[ao, r, m]);
                Texture::from_image(&format!("{name}_orm"), compose(w, h, |x, y| [red_at(ao, x, y, w, h), red_at(r, x, y, w, h), red_at(m, x, y, w, h), 255]))
            });
            let occ = self.ao.is_some().then(|| Arc::clone(&t));
            (Some(t), occ)
        } else {
            (None, self.ao.clone())
        };
        let base_color = match &self.opacity {
            None => self.color.clone(),
            Some(op) => {
                let id = format!("rgba:{:x}:{:x}", key(&self.color), op.key());
                let col = self.color.as_ref().and_then(|t| t.image());
                Some(cache.derive(id, || {
                    let op = op.image();
                    let (w, h) = common_size(&[col, op]);
                    Texture::from_image(&format!("{name}_basecolor_opacity"), compose(w, h, |x, y| {
                        let c = col.map_or([255; 4], |i| pixel_at(i, x, y, w, h));
                        let a = (c[3] as u32 * red_at(op, x, y, w, h) as u32 + 127) / 255;
                        [c[0], c[1], c[2], a as u8]
                    }))
                }))
            }
        };
        let normal = match &self.normal {
            Some(n) if self.normal_directx => {
                let src = n.image();
                Some(cache.derive(format!("flip:{:x}", n.key()), || {
                    let (w, h) = common_size(&[src]);
                    Texture::from_image(&format!("{name}_normal"), compose(w, h, |x, y| {
                        let c = src.map_or([128, 128, 255, 255], |i| i.get(x, y));
                        [c[0], 255 - c[1], c[2], 255]
                    }))
                }))
            }
            n => n.clone(),
        };
        let alpha = match base_color.as_ref().and_then(|t| t.image()) {
            Some(i) if i.has_transparency() => AlphaMode::Blend,
            _ => AlphaMode::Opaque,
        };
        Ok(MaterialMaps { base_color, metallic_roughness, occlusion, normal, emissive: self.emissive, clearcoat_map: self.clearcoat, alpha, ..Default::default() })
    }
}

/// Images decoded or packed earlier in a session. A file is read again every time and reused only
/// when its bytes are unchanged, so an edited texture is picked up.
#[derive(Debug, Clone, Default)]
pub struct TextureCache {
    map: BTreeMap<String, Arc<Texture>>,
    /// Every texture made here that a part, a snapshot or `map` may still hold.
    live: Vec<Weak<Texture>>,
    /// The images of loaded models. They have a limit of their own and leave that of `load` alone.
    models: Vec<Weak<Texture>>,
}

/// The pixels of those textures that are still held.
fn pixels_of(list: &mut Vec<Weak<Texture>>) -> usize {
    list.retain(|w| w.strong_count() > 0);
    list.iter().filter_map(|w| w.upgrade()?.size()).map(|(w, h)| w * h).sum()
}

impl TextureCache {
    fn insert(&mut self, key: String, t: Texture) -> Arc<Texture> {
        if self.map.len() >= MAX_CACHED {
            self.map.clear();
        }
        let t = Arc::new(t);
        self.live.push(Arc::downgrade(&t));
        self.map.insert(key, Arc::clone(&t));
        t
    }


    /// Every texture the scene holds, for [`crate::import::ImportOptions::known`]. Those that only
    /// wait here for a later `mat()` go when they would take the room of a model.
    pub(crate) fn known(&mut self, limit: usize) -> Vec<Arc<Texture>> {
        if pixels_of(&mut self.live) + pixels_of(&mut self.models) > limit / 2 {
            self.map.clear();
        }
        self.live.iter().chain(&self.models).filter_map(Weak::upgrade).collect()
    }

    /// Remember the images of a model, for the next one.
    pub(crate) fn adopt(&mut self, new: Vec<Weak<Texture>>) {
        self.models.extend(new);
    }

    fn derive(&mut self, key: String, make: impl FnOnce() -> Texture) -> Arc<Texture> {
        match self.map.get(&key) {
            Some(t) => Arc::clone(t),
            None => self.insert(key, make()),
        }
    }

    /// The texture at `path`, decoded from `bytes` unless they are the ones decoded before.
    pub fn load(&mut self, path: &str, bytes: Vec<u8>, sandboxed: bool) -> Result<Arc<Texture>, String> {
        let key = format!("file:{path}");
        if let Some(t) = self.map.get(&key).filter(|t| t.bytes == bytes) {
            return Ok(Arc::clone(t));
        }
        let limit = if sandboxed { MAX_LIVE_PIXELS_SANDBOX } else { MAX_LIVE_PIXELS };
        let new = image_dimensions(&bytes).map_or(0, |(w, h)| w.saturating_mul(h));
        if pixels_of(&mut self.live).saturating_add(new) > limit {
            self.map.clear();
            if pixels_of(&mut self.live).saturating_add(new) > limit {
                return Err(format!("texture '{path}': the scene's textures would pass {} megapixels; use smaller images", limit >> 20));
            }
        }
        let name = std::path::Path::new(path).file_stem().and_then(|s| s.to_str()).unwrap_or("texture");
        let t = Texture::decode(name, bytes).map_err(|e| format!("texture '{path}': {e}"))?;
        Ok(self.insert(key, t))
    }
}

/// Texture file conventions of an engine ([`profile_files`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    /// One grey image per channel; OpenGL normals.
    Separate,
    /// ORM packing and OpenGL normals: glTF, Three.js and Godot.
    Gltf,
    /// ORM packing and DirectX normals.
    Unreal,
    /// URP / Built-in: metallic in RGB with smoothness in alpha, occlusion apart, OpenGL normals.
    Unity,
    /// HDRP: mask map (metallic, occlusion, detail, smoothness).
    UnityHdrp,
}

pub const PROFILE_NAMES: [&str; 7] = ["separate", "gltf", "three", "godot", "unreal", "unity", "unity_hdrp"];

impl Profile {
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match s.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "separate" => Self::Separate,
            "gltf" | "glb" | "three" | "threejs" | "godot" => Self::Gltf,
            "unreal" | "ue" | "ue5" => Self::Unreal,
            "unity" | "unity_urp" => Self::Unity,
            "unity_hdrp" => Self::UnityHdrp,
            o => return Err(format!("unknown texture profile '{o}' (use {})", PROFILE_NAMES.join(", "))),
        })
    }
}

/// True for a texture folder: `unity.textures`, or `crate.unity.textures`. The files go inside it.
pub fn is_folder_path(path: &std::path::Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("textures"))
}

/// The profile a texture folder's name asks for, the last word before `.textures`.
pub fn folder_profile(path: &std::path::Path) -> Result<Profile, String> {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
    Profile::parse(stem.rsplit('.').next().unwrap_or(stem)).map_err(|e| format!("{e}; name the folder like unity.textures or crate.unity.textures"))
}

/// A material's images as files (`<name>_BaseColor.png`, ...) for `profile`. Images are PNG, or the
/// original JPEG where nothing had to be repacked. Images that cannot be decoded are written as
/// they are, never repacked.
pub fn profile_files(name: &str, m: &MaterialMaps, profile: Profile) -> Vec<(String, Vec<u8>)> {
    let mut out: Vec<(String, Vec<u8>)> = Vec::new();
    let name: String = name.chars().map(|c| if c.is_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect();
    let name = name.trim_start_matches('.');
    let mut raw = |suffix: &str, t: &Arc<Texture>| {
        let ext = if t.mime == "image/jpeg" { "jpg" } else { "png" };
        out.push((format!("{name}_{suffix}.{ext}"), t.bytes.clone()));
    };
    if let Some(t) = &m.base_color {
        raw("BaseColor", t);
    }
    if let Some(t) = &m.emissive {
        raw("Emissive", t);
    }
    if let Some(t) = m.normal.as_ref().filter(|t| profile != Profile::Unreal || t.image().is_none()) {
        raw("Normal", t);
    }
    if let Some(t) = &m.clearcoat_map {
        raw("Clearcoat", t);
    }
    // URP's Lit shader has no sheen.
    if let Some(t) = m.sheen_map.as_ref().filter(|_| profile != Profile::Unity) {
        raw("Sheen", t);
    }
    if let Some(t) = &m.iridescence_map {
        raw("Iridescence", t);
    }
    if let Some(t) = &m.transmission_map {
        raw("Transmission", t);
    }
    for (kind, t) in &m.extra {
        raw(kind, t);
    }
    // Laid out on the second UV set, so it cannot share an image with the others.
    if let Some(t) = m.occlusion.as_ref().filter(|_| m.occlusion_uv2) {
        raw("AO_UV2", t);
    }
    let mut put = |suffix: &str, w: usize, h: usize, px: &dyn Fn(usize, usize) -> [u8; 4]| {
        out.push((format!("{name}_{suffix}.png"), Texture::from_image(suffix, compose(w, h, px)).bytes));
    };
    if let Some(i) = m.normal.as_ref().and_then(|t| t.image()).filter(|_| profile == Profile::Unreal) {
        put("Normal", i.width, i.height, &|x, y| {
            let c = i.get(x, y);
            [c[0], 255 - c[1], c[2], 255]
        });
    }
    let (mr, ao) = (m.metallic_roughness.as_ref().and_then(|t| t.image()), m.occlusion.as_ref().filter(|_| !m.occlusion_uv2).and_then(|t| t.image()));
    if mr.is_none() && ao.is_none() {
        return out;
    }
    let (w, h) = common_size(&[mr, ao]);
    let orm = |x: usize, y: usize| -> [u8; 3] {
        let c = mr.map_or([255; 4], |i| pixel_at(i, x, y, w, h));
        [red_at(ao, x, y, w, h), c[1], c[2]]
    };
    let grey = |k: usize| move |x: usize, y: usize| { let v = orm(x, y)[k]; [v, v, v, 255] };
    match profile {
        Profile::Separate => {
            if ao.is_some() {
                put("AO", w, h, &grey(0));
            }
            if mr.is_some() {
                put("Roughness", w, h, &grey(1));
                put("Metallic", w, h, &grey(2));
            }
        }
        Profile::Gltf | Profile::Unreal => put("ORM", w, h, &|x, y| {
            let c = orm(x, y);
            [c[0], c[1], c[2], 255]
        }),
        Profile::Unity => {
            if ao.is_some() {
                put("Occlusion", w, h, &grey(0));
            }
            if mr.is_some() {
                put("MetallicSmoothness", w, h, &|x, y| {
                    let c = orm(x, y);
                    [c[2], c[2], c[2], 255 - c[1]]
                });
            }
        }
        Profile::UnityHdrp => put("MaskMap", w, h, &|x, y| {
            let c = orm(x, y);
            [c[2], c[0], 0, 255 - c[1]]
        }),
    }
    out
}

#[cfg(test)]
mod patch_tests {
    use super::{Over, Patch};

    #[test]
    fn a_patch_ends_sharply_and_shades_what_lies_beside_it() {
        let p = Patch { color: [0.1, 0.4, 0.3], ragged: 0.2, lift: 0.01 };
        let at = |green: f32, h: f32| p.at(Over::Green, [0.3, 0.3 + green, 0.2], h);
        let (k, _, rim) = at(0.2, 0.5);
        assert_eq!((k, rim), (1.0, 0.0), "inside: covered, no rim");
        let (k, shadow, _) = at(-0.2, 0.5);
        assert_eq!((k, shadow), (0.0, 1.0), "far outside: nothing");
        // The soft border of the baked colour, 0.1 wide, becomes one about 0.01 wide.
        let part = (0..100).filter(|i| { let k = at(*i as f32 * 0.001, 0.5).0; k > 0.0 && k < 1.0 }).count();
        assert!((8..=13).contains(&part), "{part}");
        let beside = at(0.02, 0.5);
        assert!(beside.0 == 0.0 && beside.1 < 0.6, "{beside:?}");
        // The height picture moves the border.
        assert!(at(0.03, 1.0).0 == 1.0 && at(0.03, 0.0).0 == 0.0);
        assert!(p.slope(1.0, 10.0) < 0.0 && p.slope(0.0, 10.0) == 0.0);
        assert_eq!(p.tint(Over::Green, [0.3, 0.33, 0.2], [0.5; 3]), p.color);
    }
}
