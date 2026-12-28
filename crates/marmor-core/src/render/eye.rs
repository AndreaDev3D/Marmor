//! A person's view: perspective from a point in or around the model, as in a first-person game.
//! Shows what a preview from far away hides, above all how blurred a texture is up close.

use super::overlay::{self, ViewStyle, Wire};
use super::{collect, shows_back, Framebuffer, Marks, RenderTri, StudioLights, TexShade, TriTex, OPAQUE_LIGHT, TRANSLUCENT_LIGHT};
use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use crate::texel;

/// A perspective camera at `eye` looking at `look`, `fov_deg` from the top to the bottom of the picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EyeCamera {
    pub eye: Vec3,
    pub look: Vec3,
    pub fov_deg: f64,
    pub width: usize,
    pub height: usize,
    /// f-number of the lens; `None` keeps everything sharp. Photos only: `look` is in focus.
    pub fstop: Option<f64>,
}

/// Largest picture side.
const MAX_SIDE: usize = 4096;

impl EyeCamera {
    pub fn validate(&self) -> Result<(), String> {
        if (self.look - self.eye).len_sq() <= 0.0 {
            return Err("camera eye and look are the same point".into());
        }
        if !(5.0..=150.0).contains(&self.fov_deg) {
            return Err(format!("camera fov must be from 5 to 150 degrees, top to bottom (got {})", self.fov_deg));
        }
        if self.fstop.is_some_and(|f| !(0.5..=64.0).contains(&f)) {
            return Err("camera fstop must be from 0.5 to 64".into());
        }
        if self.width.max(self.height) > MAX_SIDE || self.width.min(self.height) == 0 {
            return Err(format!("an eye camera's picture has 1 to {MAX_SIDE} px a side"));
        }
        Ok(())
    }

    pub fn describe(&self) -> String {
        let p = |v: Vec3| [v.x, v.y, v.z].map(super::fmt_num).join(",");
        let lens = self.fstop.map_or_else(String::new, |f| format!(" f/{}", super::fmt_num(f)));
        format!("eye=({}) look=({}) fov={}{lens} size={}x{}", p(self.eye), p(self.look), super::fmt_num(self.fov_deg), self.width, self.height)
    }
}

/// A corner of a triangle after clipping: camera coordinates (right, up, ahead) and weights of the
/// triangle's own corners.
#[derive(Clone, Copy)]
struct Corner {
    at: Vec3,
    b: [f64; 3],
}

/// The part of `poly` where `dist` is not negative.
fn clip(poly: &[Corner], dist: impl Fn(Vec3) -> f64) -> Vec<Corner> {
    let mut out = Vec::with_capacity(poly.len() + 1);
    for (i, a) in poly.iter().enumerate() {
        let b = &poly[(i + 1) % poly.len()];
        let (da, db) = (dist(a.at), dist(b.at));
        if da >= 0.0 {
            out.push(*a);
        }
        if (da >= 0.0) != (db >= 0.0) {
            let t = da / (da - db);
            out.push(Corner { at: a.at + (b.at - a.at) * t, b: std::array::from_fn(|k| a.b[k] + (b.b[k] - a.b[k]) * t) });
        }
    }
    out
}

/// A screen triangle of the clipped model.
struct Piece {
    tri: usize,
    /// Pixel x, y and depth `1 - near / distance`, which is linear on the screen.
    p: [[f32; 3]; 3],
    /// Weights of the triangle's corners at each corner of the piece, divided by the distance, and
    /// one over the distance.
    w: [[f32; 4]; 3],
    sides: u8,
    away: bool,
}

/// RGB picture, coverage mask and the share of the covered picture whose image is not magnified.
pub(super) fn render(mesh: &PolyMesh, cam: &EyeCamera, style: &mut ViewStyle, marks: &Marks) -> Result<(Vec<u8>, Vec<u8>, f64), String> {
    cam.validate()?;
    let over = if cam.width * cam.height <= 4_200_000 { 2 } else { 1 };
    style.over = over;
    let (w, h) = (cam.width * over, cam.height * over);
    let fwd = (cam.look - cam.eye).normalized();
    let right = if fwd.cross(Vec3::Z).len_sq() > 1e-12 { fwd.cross(Vec3::Z).normalized() } else { Vec3::X };
    let up = right.cross(fwd).normalized();
    let focal = h as f64 * 0.5 / (cam.fov_deg.to_radians() * 0.5).ftan();
    let reach = (cam.look - cam.eye).len();
    let near = (mesh.aabb().size().len() * 1e-3).fmin(reach * 0.05).fmax(1e-9);
    // The sides are clipped well outside the picture, only to keep pixel coordinates small.
    let (gx, gy) = (w as f64 / focal, h as f64 / focal);
    style.fit_square_for(reach * 1.5);

    // Colours of blur follow from the distance, so the density repaint only supplies the checker.
    let mut painted = *style;
    painted.density = style.density.or(style.blur.then_some(1.0));
    let (tris, _) = collect(mesh, &painted);
    let mut pieces: Vec<Piece> = Vec::new();
    for (ti, t) in tris.iter().enumerate() {
        let p = t.verts.map(|v| mesh.verts[v] - cam.eye);
        // Where the quad is bent, each piece says for itself which side it shows.
        let away = p[0].dot(t.face_n) >= 0.0;
        let own = (p[1] - p[0]).cross(p[2] - p[0]);
        if away && !t.double_sided && !t.blended && p[0].dot(own) > 1e-3 * p[0].len() * own.len() {
            continue;
        }
        let mut poly: Vec<Corner> = (0..3).map(|k| Corner { at: Vec3::new(p[k].dot(right), p[k].dot(up), p[k].dot(fwd)), b: std::array::from_fn(|i| f64::from(i == k)) }).collect();
        poly = clip(&poly, |q| q.z - near);
        for side in [Vec3::new(1.0, 0.0, gx), Vec3::new(-1.0, 0.0, gx), Vec3::new(0.0, 1.0, gy), Vec3::new(0.0, -1.0, gy)] {
            if poly.len() < 3 {
                break;
            }
            poly = clip(&poly, |q| q.dot(side));
        }
        if poly.len() < 3 {
            continue;
        }
        let screen = |c: &Corner| [(w as f64 * 0.5 + c.at.x / c.at.z * focal) as f32, (h as f64 * 0.5 - c.at.y / c.at.z * focal) as f32, (1.0 - near / c.at.z) as f32];
        let weights = |c: &Corner| { let q = 1.0 / c.at.z; [(c.b[0] * q) as f32, (c.b[1] * q) as f32, (c.b[2] * q) as f32, q as f32] };
        // A side is a mesh line when it lies on a marked side of the triangle, not on a cut.
        let bits = if style.wire == Wire::Triangles { 7 } else { t.sides };
        let on_side = |a: &Corner, b: &Corner| (0..3).any(|k| { let opposite = (k + 2) % 3; bits >> k & 1 != 0 && a.b[opposite].abs() < 1e-9 && b.b[opposite].abs() < 1e-9 });
        for i in 1..poly.len() - 1 {
            let c = [&poly[0], &poly[i], &poly[i + 1]];
            let sides = (0..3).filter(|&k| on_side(c[k], c[(k + 1) % 3])).fold(0u8, |m, k| m | 1 << k);
            let p = c.map(screen);
            let away = away && shows_back(p);
            if !away || t.double_sided || t.blended {
                pieces.push(Piece { tri: ti, p, w: c.map(weights), sides, away });
            }
        }
    }

    let lights = StudioLights::for_camera(right, up, fwd);
    let mut fb = Framebuffer { w: 0, h: 0, rgb: Vec::new(), zbuf: Vec::new(), frags: Vec::new() };
    fb.reset(w, h);
    let vp = (0, 0, w as i32, h as i32);
    let (sharp, blurred) = (std::cell::Cell::new(0usize), std::cell::Cell::new(0usize));
    for opaque in [true, false] {
        for piece in &pieces {
            let t = &tris[piece.tri];
            if t.blended == opaque {
                continue;
            }
            draw(&mut fb, piece, t, &View { mesh, lights: &lights, focal, over, style, eye: cam.eye }, vp, opaque);
        }
        fb.blend_frags();
    }
    if style.blur {
        // Counted afterwards, on what is seen.
        for piece in &pieces {
            let t = &tris[piece.tri];
            if t.blended {
                continue;
            }
            let Some(scale) = image_scale(mesh, t) else { continue };
            fb.visit(piece.p, vp, |b1, b2| {
                let q = piece.w[0][3] * (1.0 - b1 - b2) + piece.w[1][3] * b1 + piece.w[2][3] * b2;
                let per_px = scale / (q as f64 * focal / over as f64);
                let c = if per_px >= 0.99 { &sharp } else { &blurred };
                c.set(c.get() + 1);
            });
        }
    }
    if style.wire != Wire::None {
        overlay::draw_mesh_lines(&mut fb, pieces.iter().map(|x| (x.p, x.sides)), vp, over as f32, |z| z + (1.0 - z) * 2e-4 + 2e-7);
    }
    if style.rig {
        marks.draw(&mut fb, vp, over as f32 * (cam.height as f32 / 512.0).fmax(1.0), |p| {
            let p = p - cam.eye;
            let (x, y, z) = (p.dot(right), p.dot(up), p.dot(fwd));
            (z > near).then_some([(w as f64 * 0.5 + x / z * focal) as f32, (h as f64 * 0.5 - y / z * focal) as f32, (1.0 - near / z) as f32])
        });
    }
    let mask = (0..cam.width * cam.height).map(|i| u8::from(fb.zbuf[(i / cam.width * over) * w + i % cam.width * over] < 1.5)).collect();
    let total = sharp.get() + blurred.get();
    Ok((overlay::shrink(&fb.rgb[..w * h * 3], w, h, over), mask, if total == 0 { 1.0 } else { sharp.get() as f64 / total as f64 }))
}

struct View<'a> {
    mesh: &'a PolyMesh,
    lights: &'a StudioLights,
    focal: f64,
    over: usize,
    style: &'a ViewStyle,
    eye: Vec3,
}

/// Image pixels per model unit on a triangle's face.
fn image_scale(mesh: &PolyMesh, t: &RenderTri) -> Option<f64> {
    texel::face_texels(mesh, t.face, texel::ASSUMED_SIDE).map(|f| f.density).filter(|d| *d > 0.0)
}

fn draw(fb: &mut Framebuffer, piece: &Piece, t: &RenderTri, v: &View<'_>, vp: (i32, i32, i32, i32), opaque: bool) {
    // Weights of the triangle's corners and the distance at a pixel of the piece.
    let at = |b1: f32, b2: f32| {
        let b = [1.0 - b1 - b2, b1, b2];
        let s: [f32; 4] = std::array::from_fn(|k| piece.w[0][k] * b[0] + piece.w[1][k] * b[1] + piece.w[2][k] * b[2]);
        ([s[0] / s[3], s[1] / s[3], s[2] / s[3]], 1.0 / s[3])
    };
    let normal = |b: [f32; 3]| (t.corner_n[0] * b[0] as f64 + t.corner_n[1] * b[1] as f64 + t.corner_n[2] * b[2] as f64).normalized();
    let flip = if piece.away { -1.0 } else { 1.0 };
    let weights = if opaque { OPAQUE_LIGHT } else { TRANSLUCENT_LIGHT };
    let focal = v.focal as f32;
    if let Some(texels) = &t.checker {
        let scale = image_scale(v.mesh, t);
        fb.raster_tri_shaded(piece.p, vp, opaque, |b1, b2| {
            let (b, dist) = at(b1, b2);
            // Image pixels per pixel of the finished picture.
            let per_px = scale.map(|s| s as f32 * dist / focal * v.over as f32);
            let base = match per_px {
                Some(r) if v.style.blur => texel::heat((r as f64).fmin(1.0)),
                _ => t.base,
            };
            let pos = std::array::from_fn(|k| texels[0][k] * b[0] + texels[1][k] * b[1] + texels[2][k] * b[2]);
            let k = overlay::checker_tone(pos, v.style.square, overlay::checker_contrast(v.style.square, per_px.unwrap_or(1.0)));
            let c = v.lights.shade(normal(b) * flip, weights, base, [0.0; 3], [0.0; 3]);
            Some([c[0] * k, c[1] * k, c[2] * k, t.alpha])
        });
        return;
    }
    if let Some(tex) = &t.tex {
        let s = TexShade { lights: v.lights, weights, normals: t.corner_n, flip, base: t.base, emissive: t.emissive, alpha: t.alpha, trans: t.trans, gloss: t.gloss };
        let area = |a: [f32; 2], b: [f32; 2], c: [f32; 2]| ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs() * 0.5;
        let p = t.verts.map(|i| v.mesh.verts[i]);
        let real = (p[1] - p[0]).cross(p[2] - p[0]).len() * 0.5;
        // UV area of a screen pixel one unit away, facing the camera. A tilted surface packs more
        // into a pixel; half of that is left to the averaging, as a game's anisotropic filter does.
        let facing = (p[0] - v.eye).normalized().dot(t.face_n).abs().fmax(0.2) as f32;
        let unit: [f32; 6] = std::array::from_fn(|k| {
            let [a, b, c] = tex.uv_of(k);
            area(a, b, c) / real.fmax(1e-300) as f32 / (focal * focal) / facing.sqrt()
        });
        let slots = tex.slots();
        fb.raster_tri_shaded(piece.p, vp, opaque, |b1, b2| {
            let (b, dist) = at(b1, b2);
            tex.at(b, &s, |k, uv| slots[k].as_ref().map(|i| i.sample(uv, TriTex::lod(i, unit[k] * dist * dist))))
        });
        return;
    }
    fb.raster_tri_shaded(piece.p, vp, opaque, |b1, b2| {
        let n = if t.is_smooth { normal(at(b1, b2).0) } else { t.face_n };
        let c = v.lights.shade(n * flip, weights, t.base, [0.0; 3], t.emissive);
        Some([c[0], c[1], c[2], t.alpha])
    });
}
