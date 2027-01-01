//! Ultra-fast (<3 ms), zero-dependency pure-Rust headless software 3D preview renderer.
//!
//! Renders a 2x2 multi-view studio contact sheet (Front / Right / Top / Isometric 3/4)
//! with Z-buffered hemisphere+key+rim shading, per-face PBR base colors, sharp feature-edge
//! overlays, and a zero-dependency pure-Rust PNG encoder (for VLM visual inspection without
//! needing a GPU, X11/Wayland, or Blender).

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use std::cell::RefCell;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

mod eye;
pub mod gif;
mod marks;
mod overlay;
mod photo;
mod polish;
pub use eye::EyeCamera;
pub use marks::Marks;
pub(crate) use marks::moved;
pub use overlay::{ViewStyle, Wire, STYLE_NAMES};
pub use photo::{Light, Photo};

thread_local! {
    static RENDER_POOL: RefCell<Framebuffer> = const {
        RefCell::new(Framebuffer {
            w: 0,
            h: 0,
            rgb: Vec::new(),
            zbuf: Vec::new(),
            frags: Vec::new(),
        })
    };
}

/// Edge function of the directed edge `a -> b` at `(px, py)`. Evaluated directly for every pixel
/// (not stepped incrementally): the two triangles sharing an edge then get exactly opposite
/// values, so no pixel centre on a shared edge is missed by both. Stepping it in f32 drifted by
/// several units across a wide triangle and left one-pixel cracks of background that the
/// silhouette pass outlined as stray dark dashes on smooth surfaces.
#[inline(always)]
fn edge_fn(a: [f32; 3], b: [f32; 3], px: f32, py: f32) -> f32 {
    (a[0] - px) * (b[1] - py) - (b[0] - px) * (a[1] - py)
}

/// Whether the pixel centre `(px, py)` is inside (or on an edge of) the triangle; `sign` is the
/// sign of its doubled screen area.
#[inline(always)]
fn covers(p0: [f32; 3], p1: [f32; 3], p2: [f32; 3], sign: f32, px: f32, py: f32) -> bool {
    edge_fn(p1, p2, px, py) * sign >= -1e-4 && edge_fn(p2, p0, px, py) * sign >= -1e-4 && edge_fn(p0, p1, px, py) * sign >= -1e-4
}

/// Whether a triangle of an outward-wound solid shows its back on the screen, where y runs down.
/// The two triangles of a bent quad may face different ways, whatever the normal of the quad says:
/// where one of them is left out by that normal, the background shows through a closed mesh.
#[inline]
fn shows_back([p0, p1, p2]: [[f32; 3]; 3]) -> bool {
    (p1[0] - p0[0]) * (p2[1] - p0[1]) - (p2[0] - p0[0]) * (p1[1] - p0[1]) > 0.0
}

struct Framebuffer {
    w: usize,
    h: usize,
    rgb: Vec<u8>,
    zbuf: Vec<f32>,
    /// See-through surfaces in front of the opaque ones, until [`Framebuffer::blend_frags`].
    frags: Vec<Frag>,
}

/// One see-through surface at one pixel.
struct Frag {
    px: u32,
    z: f32,
    rgb: [f32; 3],
    a: f32,
}

/// Rows of see-through triangles blended together, which bounds the memory they need.
const BLEND_ROWS: i32 = 64;

impl Framebuffer {
    fn reset(&mut self, w: usize, h: usize) {
        self.w = w;
        self.h = h;
        let rgb_len = w * h * 3;
        if self.rgb.len() != rgb_len {
            self.rgb.resize(rgb_len, 0);
        }
        let inv_h = 1.0f32 / (h.max(1) as f32);
        // Subtle studio vertical gradient — fill 8 pixels (24 bytes) at a time for SIMD stores
        for (y, row) in self.rgb.chunks_exact_mut(w * 3).enumerate() {
            let t = y as f32 * inv_h;
            let r = (246.0 - 12.0 * t) as u8;
            let g = (248.0 - 11.0 * t) as u8;
            let b = (252.0 - 8.0 * t) as u8;
            let pat = [
                r, g, b, r, g, b, r, g, b, r, g, b,
                r, g, b, r, g, b, r, g, b, r, g, b,
            ];
            let mut chunks = row.chunks_exact_mut(24);
            for dst in &mut chunks {
                dst.copy_from_slice(&pat);
            }
            for dst in chunks.into_remainder().chunks_exact_mut(3) {
                dst[0] = r;
                dst[1] = g;
                dst[2] = b;
            }
        }
        let z_len = w * h;
        if self.zbuf.len() != z_len {
            self.zbuf.resize(z_len, 2.0);
        }
        // Valid projected depth is strictly in [0.0, 1.0]; 2.0 is finite sentinel for fast branchless SSAO.
        self.zbuf.fill(2.0);
    }

    #[inline]
    fn set_px(&mut self, x: i32, y: i32, r: u8, g: u8, b: u8) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let idx = (y as usize * self.w + x as usize) * 3;
        self.rgb[idx] = r;
        self.rgb[idx + 1] = g;
        self.rgb[idx + 2] = b;
    }

    fn raster_tri(
        &mut self,
        p0: [f32; 3],
        p1: [f32; 3],
        p2: [f32; 3],
        color: [u8; 3],
        vp: (i32, i32, i32, i32), // (x0, y0, x1, y1)
    ) {
        let area = (p1[0] - p0[0]) * (p2[1] - p0[1]) - (p2[0] - p0[0]) * (p1[1] - p0[1]);
        let abs_area = area.abs();
        if abs_area < 1e-4 {
            return;
        }

        let min_x = p0[0].fmin(p1[0]).fmin(p2[0]).floor() as i32;
        let max_x = p0[0].fmax(p1[0]).fmax(p2[0]).ceil() as i32;
        let min_y = p0[1].fmin(p1[1]).fmin(p2[1]).floor() as i32;
        let max_y = p0[1].fmax(p1[1]).fmax(p2[1]).ceil() as i32;

        let x0 = min_x.max(vp.0);
        let x1 = max_x.min(vp.2 - 1);
        let y0 = min_y.max(vp.1);
        let y1 = max_y.min(vp.3 - 1);
        if x0 > x1 || y0 > y1 {
            return;
        }

        let sign = area.signum();
        let inv_area_s = 1.0 / abs_area;

        // Partial derivatives of the edge functions w1, w2 wrt px and py (Pineda half-space
        // rasterizer), used to step depth; coverage itself is tested exactly per pixel (`covers`).
        let e1_dx = (p2[1] - p0[1]) * sign;
        let e1_dy = (p0[0] - p2[0]) * sign;
        let e2_dx = (p0[1] - p1[1]) * sign;
        let e2_dy = (p1[0] - p0[0]) * sign;

        let z0_s = p0[2];
        let dz_dw1 = (p1[2] - p0[2]) * inv_area_s;
        let dz_dw2 = (p2[2] - p0[2]) * inv_area_s;
        let dz_dx = e1_dx * dz_dw1 + e2_dx * dz_dw2;
        let dz_dy = e1_dy * dz_dw1 + e2_dy * dz_dw2;

        let px0 = x0 as f32 + 0.5;
        let py0 = y0 as f32 + 0.5;
        let w1_row = ((p2[0] - px0) * (p0[1] - py0) - (p0[0] - px0) * (p2[1] - py0)) * sign;
        let w2_row = ((p0[0] - px0) * (p1[1] - py0) - (p1[0] - px0) * (p0[1] - py0)) * sign;
        let mut z_row = z0_s + w1_row * dz_dw1 + w2_row * dz_dw2;

        let c0 = color[0];
        let c1 = color[1];
        let c2 = color[2];
        let x0u = x0 as usize;
        let x1u = x1 as usize;
        for y in y0..=y1 {
            let row = y as usize * self.w;
            let z_slice = &mut self.zbuf[row + x0u..=row + x1u];
            let rgb_slice = &mut self.rgb[(row + x0u) * 3..(row + x1u + 1) * 3];
            let py = y as f32 + 0.5;
            let mut z = z_row;
            let mut entered = false;
            for (dx, zslot) in z_slice.iter_mut().enumerate() {
                if covers(p0, p1, p2, sign, (x0u + dx) as f32 + 0.5, py) {
                    entered = true;
                    if z < *zslot {
                        *zslot = z;
                        let ci = dx * 3;
                        rgb_slice[ci] = c0;
                        rgb_slice[ci + 1] = c1;
                        rgb_slice[ci + 2] = c2;
                    }
                } else if entered {
                    // Triangle is convex: once we exit on this scanline we cannot re-enter!
                    break;
                }
                z += dz_dx;
            }
            z_row += dz_dy;
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "hot software triangle rasterizer taking per-vertex positions, colors, and viewport"
    )]
    fn raster_tri_gouraud(
        &mut self,
        p0: [f32; 3],
        p1: [f32; 3],
        p2: [f32; 3],
        c0: [f32; 3],
        c1: [f32; 3],
        c2: [f32; 3],
        vp: (i32, i32, i32, i32),
    ) {
        let area = (p1[0] - p0[0]) * (p2[1] - p0[1]) - (p2[0] - p0[0]) * (p1[1] - p0[1]);
        let abs_area = area.abs();
        if abs_area < 1e-4 {
            return;
        }

        let min_x = p0[0].fmin(p1[0]).fmin(p2[0]).floor() as i32;
        let max_x = p0[0].fmax(p1[0]).fmax(p2[0]).ceil() as i32;
        let min_y = p0[1].fmin(p1[1]).fmin(p2[1]).floor() as i32;
        let max_y = p0[1].fmax(p1[1]).fmax(p2[1]).ceil() as i32;

        let x0 = min_x.max(vp.0);
        let x1 = max_x.min(vp.2 - 1);
        let y0 = min_y.max(vp.1);
        let y1 = max_y.min(vp.3 - 1);
        if x0 > x1 || y0 > y1 {
            return;
        }

        let sign = area.signum();
        let inv_area_s = 1.0 / abs_area;

        let e1_dx = (p2[1] - p0[1]) * sign;
        let e1_dy = (p0[0] - p2[0]) * sign;
        let e2_dx = (p0[1] - p1[1]) * sign;
        let e2_dy = (p1[0] - p0[0]) * sign;

        let dz_dw1 = (p1[2] - p0[2]) * inv_area_s;
        let dz_dw2 = (p2[2] - p0[2]) * inv_area_s;
        let dz_dx = e1_dx * dz_dw1 + e2_dx * dz_dw2;
        let dz_dy = e1_dy * dz_dw1 + e2_dy * dz_dw2;

        let dr_dw1 = (c1[0] - c0[0]) * inv_area_s;
        let dr_dw2 = (c2[0] - c0[0]) * inv_area_s;
        let dr_dx = e1_dx * dr_dw1 + e2_dx * dr_dw2;
        let dr_dy = e1_dy * dr_dw1 + e2_dy * dr_dw2;

        let dg_dw1 = (c1[1] - c0[1]) * inv_area_s;
        let dg_dw2 = (c2[1] - c0[1]) * inv_area_s;
        let dg_dx = e1_dx * dg_dw1 + e2_dx * dg_dw2;
        let dg_dy = e1_dy * dg_dw1 + e2_dy * dg_dw2;

        let db_dw1 = (c1[2] - c0[2]) * inv_area_s;
        let db_dw2 = (c2[2] - c0[2]) * inv_area_s;
        let db_dx = e1_dx * db_dw1 + e2_dx * db_dw2;
        let db_dy = e1_dy * db_dw1 + e2_dy * db_dw2;

        let px0 = x0 as f32 + 0.5;
        let py0 = y0 as f32 + 0.5;
        let w1_row = ((p2[0] - px0) * (p0[1] - py0) - (p0[0] - px0) * (p2[1] - py0)) * sign;
        let w2_row = ((p0[0] - px0) * (p1[1] - py0) - (p1[0] - px0) * (p0[1] - py0)) * sign;
        let mut z_row = p0[2] + w1_row * dz_dw1 + w2_row * dz_dw2;
        let mut r_row = c0[0] + w1_row * dr_dw1 + w2_row * dr_dw2;
        let mut g_row = c0[1] + w1_row * dg_dw1 + w2_row * dg_dw2;
        let mut b_row = c0[2] + w1_row * db_dw1 + w2_row * db_dw2;

        let x0u = x0 as usize;
        let x1u = x1 as usize;
        for y in y0..=y1 {
            let row = y as usize * self.w;
            let z_slice = &mut self.zbuf[row + x0u..=row + x1u];
            let rgb_slice = &mut self.rgb[(row + x0u) * 3..(row + x1u + 1) * 3];
            let py = y as f32 + 0.5;
            let mut z = z_row;
            let mut r = r_row;
            let mut g = g_row;
            let mut b = b_row;
            let mut entered = false;
            for (dx, zslot) in z_slice.iter_mut().enumerate() {
                if covers(p0, p1, p2, sign, (x0u + dx) as f32 + 0.5, py) {
                    entered = true;
                    if z < *zslot {
                        *zslot = z;
                        let ci = dx * 3;
                        rgb_slice[ci] = r.clamp(0.0, 255.0) as u8;
                        rgb_slice[ci + 1] = g.clamp(0.0, 255.0) as u8;
                        rgb_slice[ci + 2] = b.clamp(0.0, 255.0) as u8;
                    }
                } else if entered {
                    break;
                }
                z += dz_dx;
                r += dr_dx;
                g += dg_dx;
                b += db_dx;
            }
            z_row += dz_dy;
            r_row += dr_dy;
            g_row += dg_dy;
            b_row += db_dy;
        }
    }

    /// Triangle whose colour is computed per pixel: `px(b1, b2)` gets the barycentric weights of
    /// `p1` and `p2` and returns RGB 0..255 plus alpha 0..1, or `None` to leave the pixel. An
    /// `opaque` triangle writes depth; a blended one is only tested against it and waits in `frags`.
    fn raster_tri_shaded(
        &mut self,
        [p0, p1, p2]: [[f32; 3]; 3],
        vp: (i32, i32, i32, i32),
        opaque: bool,
        px: impl Fn(f32, f32) -> Option<[f32; 4]>,
    ) {
        let area = (p1[0] - p0[0]) * (p2[1] - p0[1]) - (p2[0] - p0[0]) * (p1[1] - p0[1]);
        if area.abs() < 1e-4 {
            return;
        }
        let x0 = (p0[0].fmin(p1[0]).fmin(p2[0]).floor() as i32).max(vp.0);
        let x1 = (p0[0].fmax(p1[0]).fmax(p2[0]).ceil() as i32).min(vp.2 - 1);
        let y0 = (p0[1].fmin(p1[1]).fmin(p2[1]).floor() as i32).max(vp.1);
        let y1 = (p0[1].fmax(p1[1]).fmax(p2[1]).ceil() as i32).min(vp.3 - 1);
        let (sign, inv) = (area.signum(), 1.0 / area);
        for y in y0..=y1 {
            let py = y as f32 + 0.5;
            for x in x0..=x1 {
                let cx = x as f32 + 0.5;
                if !covers(p0, p1, p2, sign, cx, py) {
                    continue;
                }
                let b1 = edge_fn(p2, p0, cx, py) * inv;
                let b2 = edge_fn(p0, p1, cx, py) * inv;
                let z = p0[2] + b1 * (p1[2] - p0[2]) + b2 * (p2[2] - p0[2]);
                let i = y as usize * self.w + x as usize;
                if z >= self.zbuf[i] {
                    continue;
                }
                let Some(c) = px(b1, b2) else { continue };
                if opaque {
                    self.zbuf[i] = z;
                    for (dst, s) in self.rgb[i * 3..i * 3 + 3].iter_mut().zip(c) {
                        *dst = s.clamp(0.0, 255.0) as u8;
                    }
                } else {
                    self.frags.push(Frag { px: i as u32, z, rgb: [c[0], c[1], c[2]], a: c[3].clamp(0.0, 1.0) });
                }
            }
        }
    }

    /// Call `hit(b1, b2)` at the pixels where a triangle drawn before is what the picture shows.
    fn visit(&self, [p0, p1, p2]: [[f32; 3]; 3], vp: (i32, i32, i32, i32), hit: impl Fn(f32, f32)) {
        let area = (p1[0] - p0[0]) * (p2[1] - p0[1]) - (p2[0] - p0[0]) * (p1[1] - p0[1]);
        if area.abs() < 1e-4 {
            return;
        }
        let (sign, inv) = (area.signum(), 1.0 / area);
        for y in (p0[1].fmin(p1[1]).fmin(p2[1]).floor() as i32).max(vp.1)..=(p0[1].fmax(p1[1]).fmax(p2[1]).ceil() as i32).min(vp.3 - 1) {
            for x in (p0[0].fmin(p1[0]).fmin(p2[0]).floor() as i32).max(vp.0)..=(p0[0].fmax(p1[0]).fmax(p2[0]).ceil() as i32).min(vp.2 - 1) {
                let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                if !covers(p0, p1, p2, sign, cx, cy) {
                    continue;
                }
                let (b1, b2) = (edge_fn(p2, p0, cx, cy) * inv, edge_fn(p0, p1, cx, cy) * inv);
                if p0[2] + b1 * (p1[2] - p0[2]) + b2 * (p2[2] - p0[2]) == self.zbuf[y as usize * self.w + x as usize] {
                    hit(b1, b2);
                }
            }
        }
    }

    /// Blend the collected see-through surfaces, farthest first at every pixel. Sorting whole
    /// triangles instead leaves streaks where long ones nearly touch, as a liquid in its flask does.
    fn blend_frags(&mut self) {
        self.frags.sort_by_key(|f| (u64::from(f.px) << 32) | u64::from(!f.z.fmax(0.0).to_bits()));
        for f in &self.frags {
            let i = f.px as usize * 3;
            for (dst, s) in self.rgb[i..i + 3].iter_mut().zip(f.rgb) {
                *dst = (s.clamp(0.0, 255.0) * f.a + *dst as f32 * (1.0 - f.a)).clamp(0.0, 255.0) as u8;
            }
        }
        self.frags.clear();
    }

    /// Gouraud triangle with one opacity, tested against the opaque `zbuf`; collected in `frags`.
    #[expect(
        clippy::too_many_arguments,
        reason = "hot alpha-blended software triangle rasterizer taking per-vertex positions, colors, alpha, and viewport"
    )]
    fn raster_tri_blend(
        &mut self,
        p0: [f32; 3],
        p1: [f32; 3],
        p2: [f32; 3],
        c0: [f32; 3],
        c1: [f32; 3],
        c2: [f32; 3],
        alpha: f32,
        vp: (i32, i32, i32, i32),
    ) {
        let a = alpha.clamp(0.0, 1.0);
        if a <= 1e-4 {
            return;
        }
        let area = (p1[0] - p0[0]) * (p2[1] - p0[1]) - (p2[0] - p0[0]) * (p1[1] - p0[1]);
        let abs_area = area.abs();
        if abs_area < 1e-4 {
            return;
        }

        let min_x = p0[0].fmin(p1[0]).fmin(p2[0]).floor() as i32;
        let max_x = p0[0].fmax(p1[0]).fmax(p2[0]).ceil() as i32;
        let min_y = p0[1].fmin(p1[1]).fmin(p2[1]).floor() as i32;
        let max_y = p0[1].fmax(p1[1]).fmax(p2[1]).ceil() as i32;

        let x0 = min_x.max(vp.0);
        let x1 = max_x.min(vp.2 - 1);
        let y0 = min_y.max(vp.1);
        let y1 = max_y.min(vp.3 - 1);
        if x0 > x1 || y0 > y1 {
            return;
        }

        let sign = area.signum();
        let inv_area_s = 1.0 / abs_area;

        let e1_dx = (p2[1] - p0[1]) * sign;
        let e1_dy = (p0[0] - p2[0]) * sign;
        let e2_dx = (p0[1] - p1[1]) * sign;
        let e2_dy = (p1[0] - p0[0]) * sign;

        let dz_dw1 = (p1[2] - p0[2]) * inv_area_s;
        let dz_dw2 = (p2[2] - p0[2]) * inv_area_s;
        let dz_dx = e1_dx * dz_dw1 + e2_dx * dz_dw2;
        let dz_dy = e1_dy * dz_dw1 + e2_dy * dz_dw2;

        let dr_dw1 = (c1[0] - c0[0]) * inv_area_s;
        let dr_dw2 = (c2[0] - c0[0]) * inv_area_s;
        let dr_dx = e1_dx * dr_dw1 + e2_dx * dr_dw2;
        let dr_dy = e1_dy * dr_dw1 + e2_dy * dr_dw2;

        let dg_dw1 = (c1[1] - c0[1]) * inv_area_s;
        let dg_dw2 = (c2[1] - c0[1]) * inv_area_s;
        let dg_dx = e1_dx * dg_dw1 + e2_dx * dg_dw2;
        let dg_dy = e1_dy * dg_dw1 + e2_dy * dg_dw2;

        let db_dw1 = (c1[2] - c0[2]) * inv_area_s;
        let db_dw2 = (c2[2] - c0[2]) * inv_area_s;
        let db_dx = e1_dx * db_dw1 + e2_dx * db_dw2;
        let db_dy = e1_dy * db_dw1 + e2_dy * db_dw2;

        let px0 = x0 as f32 + 0.5;
        let py0 = y0 as f32 + 0.5;
        let w1_row = ((p2[0] - px0) * (p0[1] - py0) - (p0[0] - px0) * (p2[1] - py0)) * sign;
        let w2_row = ((p0[0] - px0) * (p1[1] - py0) - (p1[0] - px0) * (p0[1] - py0)) * sign;
        let mut z_row = p0[2] + w1_row * dz_dw1 + w2_row * dz_dw2;
        let mut r_row = c0[0] + w1_row * dr_dw1 + w2_row * dr_dw2;
        let mut g_row = c0[1] + w1_row * dg_dw1 + w2_row * dg_dw2;
        let mut b_row = c0[2] + w1_row * db_dw1 + w2_row * db_dw2;

        let x0u = x0 as usize;
        let x1u = x1 as usize;
        for y in y0..=y1 {
            let row = y as usize * self.w;
            let z_slice = &self.zbuf[row + x0u..=row + x1u];
            let py = y as f32 + 0.5;
            let mut z = z_row;
            let mut r = r_row;
            let mut g = g_row;
            let mut b = b_row;
            let mut entered = false;
            for (dx, &zslot) in z_slice.iter().enumerate() {
                if covers(p0, p1, p2, sign, (x0u + dx) as f32 + 0.5, py) {
                    entered = true;
                    if z < zslot {
                        self.frags.push(Frag { px: (row + x0u + dx) as u32, z, rgb: [r, g, b], a });
                    }
                } else if entered {
                    break;
                }
                z += dz_dx;
                r += dr_dx;
                g += dg_dx;
                b += db_dx;
            }
            z_row += dz_dy;
            r_row += dr_dy;
            g_row += dg_dy;
            b_row += db_dy;
        }
    }

    fn draw_line_z(
        &mut self,
        p0: [f32; 3],
        p1: [f32; 3],
        color: [u8; 3],
        vp: (i32, i32, i32, i32),
    ) {
        let dx = p1[0] - p0[0];
        let dy = p1[1] - p0[1];
        let steps = dx.abs().fmax(dy.abs()).ceil() as i32;
        let max_steps = (self.w.max(self.h) * 2).max(2048) as i32;
        if steps <= 0 || steps > max_steps {
            return;
        }
        let inv = 1.0 / (steps as f32);
        for s in 0..=steps {
            let t = s as f32 * inv;
            let x = (p0[0] + dx * t).round() as i32;
            let y = (p0[1] + dy * t).round() as i32;
            if x < vp.0 || x >= vp.2 || y < vp.1 || y >= vp.3 {
                continue;
            }
            let z = p0[2] + (p1[2] - p0[2]) * t - 0.0025;
            let pi = y as usize * self.w + x as usize;
            if z <= self.zbuf[pi] + 0.001 {
                let ci = pi * 3;
                // Crisp dark blend
                self.rgb[ci] = ((self.rgb[ci] as u16 * 3 + color[0] as u16 * 5) / 8) as u8;
                self.rgb[ci + 1] = ((self.rgb[ci + 1] as u16 * 3 + color[1] as u16 * 5) / 8) as u8;
                self.rgb[ci + 2] = ((self.rgb[ci + 2] as u16 * 3 + color[2] as u16 * 5) / 8) as u8;
            }
        }
    }

    /// 3 x 5 letters, `px` pixels to a dot. Returns the x after the text.
    fn draw_text(&mut self, mut x: i32, y: i32, text: &str, px: i32, ink: [u8; 3]) -> i32 {
        for ch in text.bytes() {
            let glyph: [u8; 5] = match ch {
                b'A' => [0b010, 0b101, 0b111, 0b101, 0b101],
                b'B' => [0b110, 0b101, 0b110, 0b101, 0b110],
                b'C' => [0b011, 0b100, 0b100, 0b100, 0b011],
                b'E' => [0b111, 0b100, 0b110, 0b100, 0b111],
                b'F' => [0b111, 0b100, 0b110, 0b100, 0b100],
                b'G' => [0b011, 0b100, 0b101, 0b101, 0b011],
                b'H' => [0b101, 0b101, 0b111, 0b101, 0b101],
                b'I' => [0b111, 0b010, 0b010, 0b010, 0b111],
                b'K' => [0b101, 0b101, 0b110, 0b101, 0b101],
                b'L' => [0b100, 0b100, 0b100, 0b100, 0b111],
                b'N' => [0b101, 0b111, 0b111, 0b101, 0b101],
                b'O' => [0b111, 0b101, 0b101, 0b101, 0b111],
                b'P' => [0b110, 0b101, 0b110, 0b100, 0b100],
                b'R' => [0b110, 0b101, 0b110, 0b101, 0b101],
                b'S' => [0b011, 0b100, 0b010, 0b001, 0b110],
                b'T' => [0b111, 0b010, 0b010, 0b010, 0b010],
                b'D' => [0b110, 0b101, 0b101, 0b101, 0b110],
                b'M' => [0b101, 0b111, 0b111, 0b101, 0b101],
                b'Q' => [0b010, 0b101, 0b101, 0b111, 0b011],
                b'U' => [0b101, 0b101, 0b101, 0b101, 0b111],
                b'V' => [0b101, 0b101, 0b101, 0b101, 0b010],
                b'W' => [0b101, 0b101, 0b111, 0b111, 0b101],
                b'X' => [0b101, 0b101, 0b010, 0b101, 0b101],
                b'Y' => [0b101, 0b101, 0b010, 0b010, 0b010],
                b'0' => [0b111, 0b101, 0b101, 0b101, 0b111],
                b'1' => [0b010, 0b110, 0b010, 0b010, 0b111],
                b'2' => [0b110, 0b001, 0b010, 0b100, 0b111],
                b'3' => [0b111, 0b001, 0b011, 0b001, 0b111],
                b'4' => [0b101, 0b101, 0b111, 0b001, 0b001],
                b'5' => [0b111, 0b100, 0b110, 0b001, 0b110],
                b'6' => [0b011, 0b100, 0b111, 0b101, 0b111],
                b'7' => [0b111, 0b001, 0b010, 0b010, 0b010],
                b'8' => [0b111, 0b101, 0b111, 0b101, 0b111],
                b'9' => [0b111, 0b101, 0b111, 0b001, 0b110],
                b'.' => [0, 0, 0, 0, 0b010],
                b'J' => [0b001, 0b001, 0b001, 0b101, 0b010],
                b'Z' => [0b111, 0b001, 0b010, 0b100, 0b111],
                b'_' => [0, 0, 0, 0, 0b111],
                b'-' => [0, 0, 0b111, 0, 0],
                b'/' => [0b001, 0b001, 0b010, 0b100, 0b100],
                b'=' => [0, 0b111, 0, 0b111, 0],
                _ => [0; 5],
            };
            for (row, &bits) in glyph.iter().enumerate() {
                for col in 0..3 {
                    if (bits >> (2 - col)) & 1 != 0 {
                        for dy in 0..px {
                            for dx in 0..px {
                                self.set_px(x + col * px + dx, y + row as i32 * px + dy, ink[0], ink[1], ink[2]);
                            }
                        }
                    }
                }
            }
            x += 4 * px;
        }
        x
    }
}

struct OrthoCam {
    right: Vec3,
    up: Vec3,
    fwd: Vec3, // pointing from camera toward scene
}

impl OrthoCam {
    fn from_dir(view_dir: Vec3, world_up: Vec3) -> Self {
        let fwd = view_dir.normalized();
        let right = fwd.cross(world_up).normalized();
        let up = right.cross(fwd).normalized();
        Self { right, up, fwd }
    }
}

fn project_view_bounds(verts: &[Vec3], cam: &OrthoCam) -> (f64, f64, f64, f64, f64, f64) {
    let (mut u_min, mut u_max) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut v_min, mut v_max) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut d_min, mut d_max) = (f64::INFINITY, f64::NEG_INFINITY);
    for &p in verts {
        let u = p.dot(cam.right);
        let v = p.dot(cam.up);
        let d = p.dot(cam.fwd);
        u_min = u_min.fmin(u);
        u_max = u_max.fmax(u);
        v_min = v_min.fmin(v);
        v_max = v_max.fmax(v);
        d_min = d_min.fmin(d);
        d_max = d_max.fmax(d);
    }
    (u_min, u_max, v_min, v_max, d_min, d_max)
}

type ViewSpec<'a> = (&'a str, OrthoCam, (i32, i32, i32, i32));

/// The views named by `view` (`quad` or one angle) in a `size` x `size` picture.
fn named_views(view: &str, size: usize) -> Result<Vec<ViewSpec<'static>>, String> {
    let (s, half) = (size as i32, (size / 2) as i32);
    let one = |label, dir: (f64, f64, f64), up, vp| (label, OrthoCam::from_dir(Vec3::new(dir.0, dir.1, dir.2), up), vp);
    let all = (0, 0, s, s);
    Ok(match view.to_ascii_lowercase().as_str() {
        // Each quadrant frames the mesh's exact projected extents, so long props stay readable.
        "quad" | "all" => vec![
            one("F", (0.0, 1.0, 0.0), Vec3::Z, (0, 0, half, half)),
            one("R", (-1.0, 0.0, 0.0), Vec3::Z, (half, 0, s, half)),
            one("T", (0.0, 0.0, -1.0), Vec3::Y, (0, half, half, s)),
            one("ISO", (-1.0, 1.0, -0.78), Vec3::Z, (half, half, s, s)),
        ],
        "front" | "f" => vec![one("FRONT", (0.0, 1.0, 0.0), Vec3::Z, all)],
        "back" | "b" => vec![one("BACK", (0.0, -1.0, 0.0), Vec3::Z, all)],
        "right" | "r" => vec![one("RIGHT", (-1.0, 0.0, 0.0), Vec3::Z, all)],
        "left" | "l" => vec![one("LEFT", (1.0, 0.0, 0.0), Vec3::Z, all)],
        "top" | "t" => vec![one("TOP", (0.0, 0.0, -1.0), Vec3::Y, all)],
        "iso" | "hero" => vec![one("ISO", (-1.0, 1.0, -0.78), Vec3::Z, all)],
        other => return Err(format!("unknown render view '{other}' (expected quad|front|back|right|left|top|iso)")),
    })
}

/// Fixed (measured) screen mapping: `px = off_x + u * sx`, `py = off_y - v * sy` for `u = p.right`, `v = p.up`.
#[derive(Debug, Clone, Copy)]
struct Framing {
    off_x: f64,
    off_y: f64,
    sx: f64,
    sy: f64,
}

fn render_views_rgb(
    mesh: &PolyMesh,
    (width, height): (usize, usize),
    views: &[ViewSpec<'_>],
    draw_crosshairs: bool,
    fixed: Option<Framing>,
    style: &ViewStyle,
    marks: &Marks,
) -> Result<Vec<u8>, String> {
    if mesh.faces.is_empty() || mesh.verts.is_empty() {
        return Err("cannot render empty mesh".into());
    }
    let size = width;
    let half = size / 2;

    let (tris, feature_edges) = collect(mesh, style);

    // Reusable per-view projected vertex buffer (each vertex projected ONCE per view)
    let mut proj_verts: Vec<[f32; 3]> = vec![[0.0; 3]; mesh.verts.len()];

    RENDER_POOL.with(|pool| {
        let mut fb = pool.borrow_mut();
        fb.reset(width, height);

        for (label, cam, vp) in views {
            let vpw = (vp.2 - vp.0) as f64;
            let vph = (vp.3 - vp.1) as f64;
            let (u_min, u_max, v_min, v_max, d_min, d_max) = project_view_bounds(&mesh.verts, cam);
            let d_span = (d_max - d_min).fmax(1e-4);
            let inv_d_span = 1.0 / d_span;
            let frame = fixed.unwrap_or_else(|| {
                let u_mid = 0.5 * (u_min + u_max);
                let v_mid = 0.5 * (v_min + v_max);
                let u_span = (u_max - u_min).fmax(1e-4);
                let v_span = (v_max - v_min).fmax(1e-4);
                let label_pad = 22.0f64.fmin(vph * 0.12);
                let scale = (0.86 * vpw / u_span).fmin(0.86 * (vph - label_pad) / v_span);
                let cx = vp.0 as f64 + 0.5 * vpw;
                let cy = vp.1 as f64 + 0.5 * label_pad + 0.5 * vph;
                Framing { off_x: cx - u_mid * scale, off_y: cy + v_mid * scale, sx: scale, sy: scale }
            });

            for (dst, &p) in proj_verts.iter_mut().zip(&mesh.verts) {
                let sx = frame.off_x + p.dot(cam.right) * frame.sx;
                let sy = frame.off_y - p.dot(cam.up) * frame.sy;
                let sz = (p.dot(cam.fwd) - d_min) * inv_d_span;
                *dst = [sx as f32, sy as f32, sz as f32];
            }

            // Lights attached to the camera (studio key + fill + sky/ground hemisphere)
            let lights = StudioLights::for_camera(cam.right, cam.up, cam.fwd);

            // Tight screen bounds derived directly from projected extents (zero per-triangle overhead!)
            let (bx0, bx1) = (frame.off_x + u_min * frame.sx, frame.off_x + u_max * frame.sx);
            let (by0, by1) = (frame.off_y - v_max * frame.sy, frame.off_y - v_min * frame.sy);
            let ssao_vp = (
                ((bx0.fmin(bx1)).floor() as i32 - 2).max(vp.0),
                ((by0.fmin(by1)).floor() as i32 - 2).max(vp.1),
                ((bx0.fmax(bx1)).ceil() as i32 + 2).min(vp.2),
                ((by0.fmax(by1)).ceil() as i32 + 2).min(vp.3),
            );

            // Turned away from the camera (cam.fwd points into scene).
            let mirrored = cam.right.cross(cam.up).dot(cam.fwd) * frame.sx * frame.sy > 0.0;
            let turned_away = |t: &RenderTri| t.face_n.dot(cam.fwd) > 0.05 && shows_back(t.verts.map(|v| proj_verts[v])) != mirrored;

            let mut translucent_indices: Vec<(f32, usize)> = Vec::new();
            for (ti, t) in tris.iter().enumerate() {
                // Backface cull on outward-wound solids unless double_sided
                let back_facing = turned_away(t);
                if back_facing && !t.double_sided {
                    continue;
                }
                let p0 = proj_verts[t.verts[0]];
                let p1 = proj_verts[t.verts[1]];
                let p2 = proj_verts[t.verts[2]];
                if t.blended {
                    let avg_z = (p0[2] + p1[2] + p2[2]) * (1.0 / 3.0);
                    translucent_indices.push((avg_z, ti));
                    continue;
                }
                let flip = if back_facing { -1.0 } else { 1.0 };
                if let Some(texels) = &t.checker {
                    overlay::draw_checker(&mut fb, [p0, p1, p2], *vp, texels, style.square, |b| {
                        let n = t.corner_n[0] * b[0] as f64 + t.corner_n[1] * b[1] as f64 + t.corner_n[2] * b[2] as f64;
                        lights.shade(n.normalized() * flip, OPAQUE_LIGHT, t.base, [0.0; 3], t.emissive)
                    });
                } else if let Some(tex) = &t.tex {
                    let s = TexShade { lights: &lights, weights: OPAQUE_LIGHT, normals: t.corner_n, flip, base: t.base, emissive: t.emissive, alpha: t.alpha, trans: t.trans, gloss: t.gloss };
                    tex.draw(&mut fb, [p0, p1, p2], *vp, true, &s);
                } else if t.is_smooth {
                    let shade = |nv: Vec3| lights.shade(nv * flip, OPAQUE_LIGHT, t.base, [0.0; 3], t.emissive);
                    fb.raster_tri_gouraud(
                        p0,
                        p1,
                        p2,
                        shade(t.corner_n[0]),
                        shade(t.corner_n[1]),
                        shade(t.corner_n[2]),
                        *vp,
                    );
                } else {
                    // Same lighting as the smooth path, so a flat face and a smooth face with the
                    // same normal get the same colour (no false step beside hardened bevels).
                    let c = lights.shade(t.face_n * flip, OPAQUE_LIGHT, t.base, [0.0; 3], t.emissive);
                    let col = [c[0] as u8, c[1] as u8, c[2] as u8];
                    fb.raster_tri(p0, p1, p2, col, *vp);
                }
            }

            // Crisp dark feature edges on opaque geometry (the mesh itself takes their place in a wire view)
            for &(a, b) in feature_edges.iter().filter(|_| style.wire == Wire::None) {
                fb.draw_line_z(proj_verts[a], proj_verts[b], [32, 42, 58], *vp);
            }

            // Fast branchless 3x3 depth-discontinuity silhouette & screen-space cavity AO pass
            apply_ssao_and_silhouettes(&mut fb, ssao_vp);

            // Back-to-front translucent pass, tested against the opaque zbuf and sorted per pixel.
            if !translucent_indices.is_empty() {
                translucent_indices.sort_unstable_by(|a, b| {
                    b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal)
                });
                let mut band = |y0: i32| {
                    let vp = &(vp.0, y0, vp.2, (y0 + BLEND_ROWS).min(vp.3));
                    for &(_, ti) in &translucent_indices {
                        let t = &tris[ti];
                        let back_facing = turned_away(t);
                        let flip = if back_facing { -1.0 } else { 1.0 };
                        let p0 = proj_verts[t.verts[0]];
                        let p1 = proj_verts[t.verts[1]];
                        let p2 = proj_verts[t.verts[2]];
                        if p0[1].fmin(p1[1]).fmin(p2[1]) > vp.3 as f32 || p0[1].fmax(p1[1]).fmax(p2[1]) < vp.1 as f32 {
                            continue;
                        }
                        if let Some(tex) = &t.tex {
                            let s = TexShade { lights: &lights, weights: TRANSLUCENT_LIGHT, normals: t.corner_n, flip, base: t.base, emissive: t.emissive, alpha: t.alpha, trans: t.trans, gloss: t.gloss };
                            tex.draw(&mut fb, [p0, p1, p2], *vp, false, &s);
                            continue;
                        }
                        let shade = |nv: Vec3| lights.shade(nv * flip, TRANSLUCENT_LIGHT, t.base, [0.0; 3], t.emissive);
                        let (c0, c1, c2) = if t.is_smooth {
                            (shade(t.corner_n[0]), shade(t.corner_n[1]), shade(t.corner_n[2]))
                        } else {
                            let c = shade(t.face_n);
                            (c, c, c)
                        };
                        fb.raster_tri_blend(p0, p1, p2, c0, c1, c2, t.alpha, *vp);
                    }
                    fb.blend_frags();
                };
                (vp.1..vp.3).step_by(BLEND_ROWS as usize).for_each(&mut band);
            }

            if style.wire != Wire::None {
                let seen = tris.iter().filter(|t| t.double_sided || !turned_away(t));
                let shapes = seen.map(|t| (t.verts.map(|v| proj_verts[v]), if style.wire == Wire::Triangles { 7 } else { t.sides }));
                overlay::draw_mesh_lines(&mut fb, shapes, *vp, style.over as f32, |z| z + 5e-5);
            }
            if style.rig {
                let wide = style.over as f32 * (vph / style.over as f64 / 512.0).fmax(1.0) as f32;
                marks.draw(&mut fb, *vp, wide, |p| {
                    Some([(frame.off_x + p.dot(cam.right) * frame.sx) as f32, (frame.off_y - p.dot(cam.up) * frame.sy) as f32, ((p.dot(cam.fwd) - d_min) * inv_d_span) as f32])
                });
            }
            if !label.is_empty() {
                let k = style.over as i32;
                fb.draw_text(vp.0 + 8 * k, vp.1 + 8 * k, label, 2 * k, [70, 82, 102]);
            }
        }

        if draw_crosshairs {
            for d in 0..style.over as i32 {
                for x in 0..size as i32 {
                    fb.set_px(x, half as i32 + d, 196, 204, 218);
                }
                for y in 0..size as i32 {
                    fb.set_px(half as i32 + d, y, 196, 204, 218);
                }
            }
        }

        Ok(fb.rgb[..width * height * 3].to_vec())
    })
}

/// Glass and water that let light through are translucent in the preview too.
fn seen_through(alpha: f32, trans: f32) -> f32 {
    if trans > 1e-4 && alpha >= 0.995 { (1.0 - 0.72 * trans).clamp(0.12, 0.95) } else { alpha }
}

/// One triangle of the picture, with everything needed to shade it.
struct RenderTri {
    verts: [usize; 3],
    face_n: Vec3,
    corner_n: [Vec3; 3],
    is_smooth: bool,
    base: [f32; 3],
    emissive: [f32; 3],
    gloss: [f32; 2],
    alpha: f32,
    /// Transmission, where the material has an image of it.
    trans: f32,
    double_sided: bool,
    /// Drawn in the back-to-front pass, without depth writes.
    blended: bool,
    tex: Option<TriTex>,
    /// Bit `k`: the side from corner `k` to the next is an edge of the polygon, not a diagonal.
    sides: u8,
    /// The face and the three of its corners this triangle joins.
    face: usize,
    corners: [usize; 3],
    /// Corner positions in image pixels, for the checker of a density view.
    checker: Option<[[f32; 2]; 3]>,
}

/// The triangles of `mesh` with face and corner normals and base colours, and its sharp edges
/// (avoids re-projecting shared verts per face).
fn collect(mesh: &PolyMesh, style: &ViewStyle) -> (Vec<RenderTri>, Vec<(usize, usize)>) {
    let corner_normals = if mesh.smooth_angle_deg.is_some() || crate::marks::custom_normals_world(mesh).is_some() {
        Some(mesh.compute_corner_normals())
    } else {
        None
    };

    let second_uvs = if crate::bake::ao::reads_second_set(mesh) { crate::marks::second_uvs(mesh) } else { None };
    // The active colour attribute (vcolor) multiplies the material colour, averaged per triangle.
    let layer_cols = crate::shape_keys::corner_colors(mesh);
    let corner_base = if layer_cols.is_some() { crate::attributes::corner_offsets(mesh) } else { Vec::new() };
    let tint = |fi: usize, base: [f32; 3], corners: [usize; 3]| -> [f32; 3] {
        let Some(cols) = &layer_cols else { return base };
        let mut avg = [0.0f32; 3];
        for c in corners {
            let col = cols[corner_base[fi] + c];
            for k in 0..3 {
                avg[k] += col[k] / 3.0;
            }
        }
        // Without a material the colour attribute is the colour (Blender's Attribute viewport colour).
        if mesh.materials.get(mesh.faces[fi].mat_id as usize).is_none() {
            return avg;
        }
        [base[0] * avg[0], base[1] * avg[1], base[2] * avg[2]]
    };
    let mut tris: Vec<RenderTri> = Vec::with_capacity(mesh.faces.len() * 2);
    let face_tris = mesh.render_triangles();
    // A relief image is read in the directions it was baked in.
    let bumpy = mesh.materials.iter().any(|m| m.maps.as_ref().is_some_and(|x| x.normal.is_some()));
    let tangents = corner_normals.as_ref().filter(|_| bumpy).map(|n| crate::bake::corner_tangents(mesh, n, &face_tris));
    let mut face_normals: Vec<Vec3> = Vec::with_capacity(mesh.faces.len());
    let mut edge_runs: Vec<(u64, u32)> = Vec::with_capacity(mesh.faces.len() * 4);
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = mesh.face_normal(fi);
        face_normals.push(n);
        let mut through = 0.0;
        let (base_rgb, emissive_rgb, alpha, double_sided) =
            if let Some(mat) = mesh.materials.get(f.mat_id as usize) {
                let raw_a = mat.color[3].clamp(0.0, 1.0);
                let trans = mat.transmission.clamp(0.0, 1.0);
                // Where an image tells how much light passes, each pixel decides.
                let mapped = mat.maps.as_ref().is_some_and(|x| x.transmission_map.is_some());
                let eff_a = if mapped { raw_a } else { seen_through(raw_a, trans) };
                through = if mapped { trans } else { 0.0 };
                let em_s = mat.emissive_strength.fmax(0.0);
                (
                    [mat.color[0], mat.color[1], mat.color[2]],
                    [mat.emissive[0] * em_s, mat.emissive[1] * em_s, mat.emissive[2] * em_s],
                    eff_a,
                    mat.double_sided,
                )
            } else {
                ([0.66, 0.75, 0.86], [0.0, 0.0, 0.0], 1.0, false)
            };
        let tex_blend = mesh.materials.get(f.mat_id as usize).is_some_and(|m| {
            m.maps.as_ref().is_some_and(|x| x.has_textures() && x.alpha == crate::texture::AlphaMode::Blend)
        });
        let is_trans = alpha < 0.995 || tex_blend;
        let nv_f = f.verts.len();
        if !is_trans {
            for i in 0..nv_f {
                let u = f.verts[i];
                let v = f.verts[(i + 1) % nv_f];
                if u != v {
                    let (lo, hi) = if u < v { (u as u64, v as u64) } else { (v as u64, u as u64) };
                    edge_runs.push(((lo << 32) | hi, fi as u32));
                }
            }
        }
        if n.len_sq() <= 1e-18 {
            continue;
        }
        if let Some(ref all_cn) = corner_normals {
            let cn = &all_cn[fi];
            for &[ca, cb, cc] in face_tris[fi].iter() {
                let n0 = cn[ca];
                let n1 = cn[cb];
                let n2 = cn[cc];
                let is_smooth = (n0 - n1).len_sq() > 1e-6
                    || (n0 - n2).len_sq() > 1e-6
                    || (n0 - n).len_sq() > 1e-6;
                tris.push(RenderTri {
                    verts: [f.verts[ca], f.verts[cb], f.verts[cc]],
                    face_n: n,
                    corner_n: [n0, n1, n2],
                    is_smooth,
                    base: tint(fi, base_rgb, [ca, cb, cc]),
                    emissive: emissive_rgb,
                    gloss: mesh.materials.get(f.mat_id as usize).map_or([0.0, 0.5], |m| [m.metallic, m.roughness]),
                    alpha,
                    trans: through,
                    double_sided,
                    blended: is_trans,
                    tex: TriTex::new(mesh, second_uvs, fi, [ca, cb, cc]).map(|t| t.rounded(tangents.as_ref().map(|l| &l[fi][..]), [ca, cb, cc], [n0, n1, n2])),
                    sides: polygon_sides([ca, cb, cc], nv_f),
                    face: fi,
                    corners: [ca, cb, cc],
                    checker: None,
                });
            }
        } else {
            for &tri_corners in face_tris[fi].iter() {
                let tri = tri_corners.map(|k| f.verts[k]);
                let corners = if layer_cols.is_some() {
                    tri.map(|v| f.verts.iter().position(|&w| w == v).unwrap_or(0))
                } else {
                    [0, 0, 0]
                };
                tris.push(RenderTri {
                    verts: tri,
                    face_n: n,
                    corner_n: [n, n, n],
                    is_smooth: false,
                    base: tint(fi, base_rgb, corners),
                    emissive: emissive_rgb,
                    gloss: mesh.materials.get(f.mat_id as usize).map_or([0.0, 0.5], |m| [m.metallic, m.roughness]),
                    alpha,
                    trans: through,
                    double_sided,
                    blended: is_trans,
                    tex: TriTex::new(mesh, second_uvs, fi, tri_corners),
                    sides: polygon_sides(tri_corners, nv_f),
                    face: fi,
                    corners: tri_corners,
                    checker: None,
                });
            }
        }
    }
    if style.clay || style.density.is_some() {
        overlay::repaint(mesh, &mut tris, style);
    }

    // Collect crisp feature edges (respecting smooth_angle_deg so smooth curved surfaces stay clean)
    edge_runs.sort_unstable_by_key(|&(k, _)| k);
    let edge_angle_deg = mesh.smooth_angle_deg.map(|a| a.clamp(22.0, 89.0)).unwrap_or(22.0);
    // The shading's rule (crate::normals::sharp_cos): an edge exactly at the angle is smooth, so
    // it gets no line either.
    let cos_thresh = crate::normals::sharp_cos(edge_angle_deg);
    let mut feature_edges: Vec<(usize, usize)> = Vec::new();
    let mut ei = 0usize;
    while ei < edge_runs.len() {
        let key = edge_runs[ei].0;
        let mut ej = ei + 1;
        while ej < edge_runs.len() && edge_runs[ej].0 == key {
            ej += 1;
        }
        let is_sharp = if ej - ei != 2 {
            true
        } else {
            let n0 = face_normals[edge_runs[ei].1 as usize];
            let n1 = face_normals[edge_runs[ei + 1].1 as usize];
            n0.len_sq() > 1e-18 && n1.len_sq() > 1e-18 && n0.dot(n1) < cos_thresh
        };
        if is_sharp {
            feature_edges.push(((key >> 32) as usize, (key & 0xFFFF_FFFF) as usize));
        }
        ei = ej;
    }

    (tris, feature_edges)
}

/// Render a 2x2 multi-view orthographic + isometric contact sheet of `mesh` into a PNG file.
/// `size` is the total square width & height in pixels (e.g. `512` -> four 256x256 views).
pub fn render_quad_png(mesh: &PolyMesh, path: &Path, size: usize) -> Result<(), String> {
    let bytes = render_quad_png_bytes(mesh, size)?;
    let f = File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
    let mut w = BufWriter::new(f);
    w.write_all(&bytes).map_err(|e| e.to_string())?;
    w.flush().map_err(|e| e.to_string())
}

/// Render a 2x2 studio contact sheet directly to PNG bytes in memory (<3 ms for 512x512).
pub fn render_quad_png_bytes(mesh: &PolyMesh, size: usize) -> Result<Vec<u8>, String> {
    render_view_png_bytes(mesh, size, "quad")
}

/// Render a named view (`quad`, `front`, `back`, `right`, `left`, `top`, `iso`) directly to PNG
/// bytes. Overlays follow the name: `iso+wire` (see [`ViewStyle`]).
pub fn render_view_png_bytes(mesh: &PolyMesh, size: usize, view: &str) -> Result<Vec<u8>, String> {
    render_view_png_bytes_in(mesh, size, view, crate::units::Unit::default())
}

/// [`render_view_png_bytes`] of a model in `unit`, which a density view counts pixels per metre in.
pub fn render_view_png_bytes_in(mesh: &PolyMesh, size: usize, view: &str, unit: crate::units::Unit) -> Result<Vec<u8>, String> {
    render_view_png_marked(mesh, size, view, unit, &Marks::default())
}

/// [`render_view_png_bytes_in`] with what `+rig` draws over the picture (see [`crate::scene::Scene::marks`]).
pub fn render_view_png_marked(mesh: &PolyMesh, size: usize, view: &str, unit: crate::units::Unit, marks: &Marks) -> Result<Vec<u8>, String> {
    let (size, rgb) = render_view_rgb_in(mesh, size, view, unit, marks)?;
    Ok(encode_png_rgb(size as u32, size as u32, &rgb))
}

/// Does the view ask for bones, joints and sockets?
pub(crate) fn wants_marks(view: &str) -> bool {
    view.split('@').next().is_some_and(|v| v.split('+').skip(1).any(|w| overlay::is_rig(w.trim())))
}

/// The view that makes a film of `view` when the file `ext` holds one: `iso@open` becomes
/// `iso+gif@open` for a `.gif`. Any other extension leaves it as it is.
pub fn view_for(ext: &str, view: &str) -> String {
    let (name, clip) = view.split_at(view.find('@').unwrap_or(view.len()));
    if !ext.trim_start_matches('.').eq_ignore_ascii_case("gif") || takes_film(name).is_some() {
        return view.to_string();
    }
    format!("{name}+gif{clip}")
}

/// The view without `+gif`, when it asks for a film.
pub(crate) fn takes_film(view: &str) -> Option<String> {
    let words: Vec<&str> = view.split('+').collect();
    let rest: Vec<&str> = words.iter().copied().filter(|w| !w.trim().eq_ignore_ascii_case("gif")).collect();
    (rest.len() < words.len()).then(|| rest.join("+"))
}

/// The pixels of [`render_view_png_bytes_in`] and the side of the square, which is kept between 128
/// and 2048.
pub(crate) fn render_view_rgb_in(mesh: &PolyMesh, size: usize, view: &str, unit: crate::units::Unit, marks: &Marks) -> Result<(usize, Vec<u8>), String> {
    let size = size.clamp(128, 2048);
    let (name, mut style) = ViewStyle::split(view)?;
    if style.is_plain() {
        let rgb = render_views_rgb(mesh, (size, size), &named_views(&name, size)?, matches!(name.to_ascii_lowercase().as_str(), "quad" | "all"), None, &style, marks)?;
        return Ok((size, rgb));
    }
    if let Some(p) = &style.photo {
        let rgb = photo::named(mesh, size, &named_views(&name, size)?, p, &style)?;
        return Ok((size, rgb));
    }
    style.prepare(mesh, unit);
    let big = size * style.over;
    let views = named_views(&name, big)?;
    style.fit_square(mesh, big / if views.len() > 1 { 2 } else { 1 });
    let rgb = render_views_rgb(mesh, (big, big), &views, views.len() > 1, None, &style, marks)?;
    let mut rgb = overlay::shrink(&rgb, big, big, style.over);
    overlay::draw_legend(&mut rgb, size, size, &style, None, marks);
    Ok((size, rgb))
}

/// Render a named view (`quad`, `front`, `back`, `right`, `left`, `top`, `iso`) to a PNG file.
pub fn render_view_png(mesh: &PolyMesh, path: &Path, size: usize, view: &str) -> Result<(), String> {
    render_view_png_in(mesh, path, size, view, crate::units::Unit::default())
}

/// [`render_view_png`] of a model in `unit`.
pub fn render_view_png_in(mesh: &PolyMesh, path: &Path, size: usize, view: &str, unit: crate::units::Unit) -> Result<(), String> {
    let bytes = render_view_png_bytes_in(mesh, size, view, unit)?;
    let f = File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
    let mut w = BufWriter::new(f);
    w.write_all(&bytes).map_err(|e| e.to_string())?;
    w.flush().map_err(|e| e.to_string())
}

/// Which sides of a face's triangle (corners `t` of `n`) are sides of the face.
fn polygon_sides(t: [usize; 3], n: usize) -> u8 {
    (0..3).filter(|&k| { let (a, b) = (t[k], t[(k + 1) % 3]); (a + 1) % n == b || (b + 1) % n == a }).fold(0, |m, k| m | 1 << k)
}

/// What a textured triangle needs to be shaded per pixel.
struct TriTex {
    maps: std::sync::Arc<crate::texture::MaterialMaps>,
    /// Corner UVs after the material's UV transform.
    uv: [[f32; 2]; 3],
    /// Corner UVs of an occlusion image on the second UV map.
    uv2: Option<[[f32; 2]; 3]>,
    /// Corner UVs of the detail textures on the second UV map, with the surface directions of +U and +V.
    detail: Option<([[f32; 2]; 3], Vec3, Vec3)>,
    /// Surface directions of +U and +V (unit; zero where the UVs are degenerate).
    tangent: Vec3,
    bitangent: Vec3,
    /// The directions of +U at the corners as the bake and the engines blend them, and the side
    /// +V lies on. Without them every triangle bends the light its own way, and the borders of the
    /// layout show as edges on a smooth skin.
    round: Option<([Vec3; 3], f64)>,
}

impl TriTex {
    /// Take over the corner directions `t` ([`crate::bake::corner_tangents`]).
    fn rounded(mut self, t: Option<&[[f32; 4]]>, corners: [usize; 3], normals: [Vec3; 3]) -> Self {
        let plain = self.maps.uv.rotate_deg == 0.0 && self.maps.uv.scale.iter().all(|s| *s > 0.0);
        if let Some(t) = t.filter(|_| plain && self.tangent != Vec3::ZERO) {
            let at = corners.map(|c| Vec3::new(f64::from(t[c][0]), f64::from(t[c][1]), f64::from(t[c][2])));
            if at.iter().all(|a| a.dot(self.tangent) > 0.0) {
                let side = normals[0].cross(self.tangent).dot(self.bitangent);
                self.round = Some((at, if side < 0.0 { -1.0 } else { 1.0 }));
            }
        }
        self
    }

    /// The directions of +U and +V at barycentric weights `b` under the shading normal `n`.
    fn axes(&self, b: [f32; 3], n: Vec3) -> (Vec3, Vec3) {
        self.round.map_or((self.tangent, self.bitangent), |(t, side)| {
            let u = t[0] * f64::from(b[0]) + t[1] * f64::from(b[1]) + t[2] * f64::from(b[2]);
            (u, n.cross(u) * side)
        })
    }

    /// `second`: the mesh's second UV map, when a material reads it.
    fn new(mesh: &PolyMesh, second: Option<&[Vec<[f32; 2]>]>, fi: usize, corners: [usize; 3]) -> Option<Self> {
        let f = &mesh.faces[fi];
        let maps = mesh.materials.get(f.mat_id as usize)?.maps.as_ref().filter(|m| m.has_textures())?;
        // A face without UVs reads the image at (0, 0), as in `.glb`.
        let uv = corners.map(|c| maps.uv.apply(f.uvs.get(c).copied().unwrap_or([0.0, 0.0])));
        let p = corners.map(|c| mesh.verts[f.verts[c]]);
        let (e1, e2) = (p[1] - p[0], p[2] - p[0]);
        let axes = |uv: &[[f32; 2]; 3]| {
            let d = |k: usize, a: usize| (uv[k][a] - uv[0][a]) as f64;
            let det = d(1, 0) * d(2, 1) - d(2, 0) * d(1, 1);
            if det.abs() > 1e-18 {
                (((e1 * d(2, 1) - e2 * d(1, 1)) * (1.0 / det)).normalized(), ((e2 * d(1, 0) - e1 * d(2, 0)) * (1.0 / det)).normalized())
            } else {
                (Vec3::ZERO, Vec3::ZERO)
            }
        };
        let (tangent, bitangent) = axes(&uv);
        let on_second = second.map(|l| corners.map(|c| l[fi].get(c).copied().unwrap_or([0.0, 0.0])));
        let uv2 = on_second.filter(|_| maps.occlusion_uv2);
        let detail = on_second.filter(|_| !maps.detail.is_empty()).map(|uv| {
            let (u, v) = axes(&uv);
            (uv, u, v)
        });
        Some(Self { maps: std::sync::Arc::clone(maps), uv, uv2, detail, tangent, bitangent, round: None })
    }

    /// Texture reduction per image so about one texel lands on each pixel. `per_px` is the UV area
    /// of a pixel (constant over a triangle in an orthographic view).
    fn lod(t: &crate::texture::Texture, per_px: f32) -> usize {
        let Some((w, h)) = t.size() else { return 0 };
        let mut texels = (per_px * (w * h) as f32).sqrt();
        let mut lod = 0;
        while texels > 1.5 && lod < 16 {
            texels *= 0.5;
            lod += 1;
        }
        lod
    }

    fn draw(&self, fb: &mut Framebuffer, p: [[f32; 3]; 3], vp: (i32, i32, i32, i32), opaque: bool, s: &TexShade<'_>) {
        let area = |a: [f32; 2], b: [f32; 2], c: [f32; 2]| ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs();
        let screen = area([p[0][0], p[0][1]], [p[1][0], p[1][1]], [p[2][0], p[2][1]]);
        let mut k = 0;
        let slots = self.slots().map(|t| {
            let [a, b, c] = self.uv_of(k);
            k += 1;
            t.map(|t| (std::sync::Arc::clone(t), Self::lod(t, area(a, b, c) / screen.fmax(1e-6))))
        });
        fb.raster_tri_shaded(p, vp, opaque, |b1, b2| self.at([1.0 - b1 - b2, b1, b2], s, |k, uv| slots[k].as_ref().map(|(t, lod)| t.sample(uv, *lod))));
    }

    /// The images in the order [`Self::at`] reads them.
    fn slots(&self) -> [Option<&std::sync::Arc<crate::texture::Texture>>; 6] {
        let m = &*self.maps;
        [&m.base_color, &m.normal, &m.occlusion, &m.emissive, &m.metallic_roughness, &m.transmission_map].map(Option::as_ref)
    }

    /// The corner UVs slot `k` is read at.
    fn uv_of(&self, k: usize) -> [[f32; 2]; 3] {
        self.uv2.filter(|_| k == 2).unwrap_or(self.uv)
    }

    /// Colour and opacity at barycentric weights `b`; `read(k, uv)` samples the colour, normal,
    /// occlusion, emissive, metal-roughness and transmission image (`k` 0 to 5). `None`: cut out.
    fn at(&self, [b0, b1, b2]: [f32; 3], s: &TexShade<'_>, read: impl Fn(usize, [f32; 2]) -> Option<[f32; 4]>) -> Option<[f32; 4]> {
        let m = &*self.maps;
        let mix = |c: [[f32; 2]; 3]| std::array::from_fn(|k| c[0][k] * b0 + c[1][k] * b1 + c[2][k] * b2);
        let uv = mix(self.uv);
        let read = |k: usize| read(k, if k == 2 { self.uv2.map_or(uv, mix) } else { uv });
        {
            let c = read(0).unwrap_or([1.0; 4]);
            let mut alpha = c[3] * s.alpha;
            if matches!(m.alpha, crate::texture::AlphaMode::Mask(cut) if alpha < cut) {
                return None;
            }
            if s.trans > 0.0 {
                alpha = seen_through(alpha, s.trans * read(5).map_or(1.0, |t| t[0]));
            }
            let mut n = (s.normals[0] * b0 as f64 + s.normals[1] * b1 as f64 + s.normals[2] * b2 as f64).normalized();
            if let Some(t) = read(1) {
                let k = 2.0 * m.normal_strength as f64;
                let (x, y, z) = ((t[0] as f64 - 0.5) * k, (t[1] as f64 - 0.5) * k, t[2] as f64 * 2.0 - 1.0);
                let (u, v) = self.axes([b0, b1, b2], n);
                n = (u * x + v * y + n * z.fmax(1e-3)).normalized();
            }
            let occ = read(2).map_or(1.0, |t| 1.0 + m.ao_strength * (t[0] - 1.0));
            let em = read(3).unwrap_or([1.0; 4]);
            let mr = read(4).unwrap_or([1.0; 4]);
            let (metal, rough) = ((s.gloss[0] * mr[2]).clamp(0.0, 1.0), (s.gloss[1] * mr[1]).clamp(0.0, 1.0));
            let base: [f32; 3] = std::array::from_fn(|k| s.base[k] * c[k]);
            let shine = s.lights.reflect(n * s.flip, rough);
            // Metals reflect in their own colour and have no diffuse part; other surfaces add a
            // little uncoloured shine.
            let rgb = s.lights.shade(
                n * s.flip,
                s.weights,
                std::array::from_fn(|k| base[k] * occ * (1.0 - 0.85 * metal)),
                std::array::from_fn(|k| occ * shine * (metal * base[k] + (1.0 - metal) * 0.05)),
                std::array::from_fn(|k| s.emissive[k] * em[k]),
            );
            Some([rgb[0], rgb[1], rgb[2], alpha])
        }
    }
}

/// Per-triangle lighting inputs of [`TriTex::draw`].
struct TexShade<'a> {
    lights: &'a StudioLights,
    weights: LightWeights,
    normals: [Vec3; 3],
    flip: f64,
    base: [f32; 3],
    emissive: [f32; 3],
    alpha: f32,
    trans: f32,
    /// Metallic and roughness factors of the material.
    gloss: [f32; 2],
}

/// Ambient and key-light weights of one surface class (the hemisphere and fill weights are shared).
#[derive(Clone, Copy)]
struct LightWeights {
    ambient: f64,
    key: f64,
}

const OPAQUE_LIGHT: LightWeights = LightWeights { ambient: 0.24, key: 0.52 };
/// Glass and other translucent faces: a little more ambient, a little less key.
const TRANSLUCENT_LIGHT: LightWeights = LightWeights { ambient: 0.28, key: 0.48 };

/// The preview's studio lights, attached to the camera.
struct StudioLights {
    key_dir: Vec3,
    fill_dir: Vec3,
    /// Towards the camera.
    view: Vec3,
}

impl StudioLights {
    fn for_camera(right: Vec3, up: Vec3, fwd: Vec3) -> Self {
        Self {
            key_dir: (right * 0.45 + up * 0.65 - fwd * 0.62).normalized(),
            fill_dir: (-right * 0.6 + up * 0.3 - fwd * 0.5).normalized(),
            view: (-fwd).normalized(),
        }
    }

    /// Brightness reflected at normal `n`: a studio of bright sky, dim floor and the two lights,
    /// blurred by `rough`. Display values, like the rest of the preview.
    fn reflect(&self, n: Vec3, rough: f32) -> f32 {
        let r = n * (2.0 * n.dot(self.view)) - self.view;
        let blur = rough as f64;
        // Sky over floor with a horizon that softens with roughness.
        let edge = 0.12 + 0.9 * blur;
        let sky = (0.5 + 0.5 * r.z / edge).clamp(0.0, 1.0);
        let env = 0.34 + 0.50 * sky * sky * (3.0 - 2.0 * sky);
        let power = 2.0 / (blur * blur * blur * blur).fmax(2e-3);
        let glint = |l: Vec3| (r.dot(l).fmax(0.0)).fpowf(power * 0.25) * (1.15 - blur).fmax(0.0);
        (env + 0.9 * glint(self.key_dir) + 0.3 * glint(self.fill_dir)) as f32
    }

    /// Colour (0..255 per channel) of a surface with camera-facing normal `n`. The one lighting
    /// function for flat, smooth and translucent faces: equal normals give equal colours. Key and
    /// fill are Lambert terms (a face turned away from a light gets none of it), so a face turned
    /// away from the key falls to ambient + sky/ground hemisphere + fill and stays readable.
    /// `shine` is what the surface reflects; `glow` is its own light, and where that is too bright for
    /// the picture it keeps its colour (a red lamp is red, not white).
    fn shade(&self, n: Vec3, w: LightWeights, base: [f32; 3], shine: [f32; 3], glow: [f32; 3]) -> [f32; 3] {
        let ndotk = n.dot(self.key_dir).fmax(0.0);
        let ndotf = n.dot(self.fill_dir).fmax(0.0);
        let hemi = 0.5 + 0.5 * n.z;
        let lum = (w.ambient + 0.16 * hemi + w.key * ndotk + 0.18 * ndotf) as f32;
        let mut rgb: [f32; 3] = std::array::from_fn(|k| base[k] * lum + shine[k] + glow[k]);
        if glow.iter().any(|g| *g > 0.0) {
            let most = rgb[0].fmax(rgb[1]).fmax(rgb[2]).fmax(1.0);
            rgb = rgb.map(|v| v / most);
        }
        rgb.map(|v| (v * 255.0).clamp(0.0, 255.0))
    }
}

/// Fast branchless screen-space ambient occlusion (cavity darkening) + outer/step depth silhouette pass.
fn apply_ssao_and_silhouettes(fb: &mut Framebuffer, vp: (i32, i32, i32, i32)) {
    let x0 = (vp.0 + 1).max(1) as usize;
    let x1 = (vp.2 - 1).min(fb.w as i32 - 1) as usize;
    let y0 = (vp.1 + 1).max(1) as usize;
    let y1 = (vp.3 - 1).min(fb.h as i32 - 1) as usize;
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let w = fb.w;
    let zbuf = &fb.zbuf;
    for y in y0..y1 {
        let prev = &zbuf[(y - 1) * w..y * w];
        let cur = &zbuf[y * w..(y + 1) * w];
        let next = &zbuf[(y + 1) * w..(y + 2) * w];
        let rgb_row = &mut fb.rgb[y * w * 3..(y + 1) * w * 3];
        for x in x0..x1 {
            let z = cur[x];
            if z > 1.5 {
                continue;
            }
            let n0 = cur[x - 1];
            let n1 = cur[x + 1];
            let n2 = prev[x];
            let n3 = next[x];
            let n4 = prev[x - 1];
            let n5 = prev[x + 1];
            let n6 = next[x - 1];
            let n7 = next[x + 1];
            // Branchless SIMD-friendly min/max across all 8 neighbors: skips ~85% of flat interior pixels!
            let max_n = n0.fmax(n1).fmax(n2.fmax(n3)).fmax(n4.fmax(n5).fmax(n6.fmax(n7)));
            let min_n = n0.fmin(n1).fmin(n2.fmin(n3)).fmin(n4.fmin(n5).fmin(n6.fmin(n7)));
            let max_dz = z - min_n;
            if max_n > 1.5 || max_dz > 0.045 {
                let ci = x * 3;
                rgb_row[ci] = ((rgb_row[ci] as u16 * 3 + 150) >> 3) as u8;
                rgb_row[ci + 1] = ((rgb_row[ci + 1] as u16 * 3 + 190) >> 3) as u8;
                rgb_row[ci + 2] = ((rgb_row[ci + 2] as u16 * 3 + 260) >> 3) as u8;
            } else if max_dz > 0.0025 {
                let mut occl = 0.0f32;
                for nz in [n0, n1, n2, n3, n4, n5, n6, n7] {
                    let dz = z - nz;
                    if dz > 0.0025 {
                        occl += dz;
                    }
                }
                let factor = 1.0 - (occl * 2.8).fmin(0.32);
                let ci = x * 3;
                rgb_row[ci] = (rgb_row[ci] as f32 * factor) as u8;
                rgb_row[ci + 1] = (rgb_row[ci + 1] as f32 * factor) as u8;
                rgb_row[ci + 2] = (rgb_row[ci + 2] as f32 * factor) as u8;
            }
        }
    }
}

const fn rev_bits(val: u32, n: u8) -> u16 {
    let mut rev = 0u32;
    let mut i = 0u8;
    while i < n {
        if (val >> (n - 1 - i)) & 1 != 0 {
            rev |= 1 << i;
        }
        i += 1;
    }
    rev as u16
}

const FIXED_LIT_LUT: [(u16, u8); 288] = {
    let mut t = [(0u16, 0u8); 288];
    let mut s = 0usize;
    while s < 288 {
        let (code, bits) = if s <= 143 {
            (0x30 + s as u32, 8u8)
        } else if s <= 255 {
            (0x190 + (s - 144) as u32, 9u8)
        } else if s <= 279 {
            ((s - 256) as u32, 7u8)
        } else {
            (0xC0 + (s - 280) as u32, 8u8)
        };
        t[s] = (rev_bits(code, bits), bits);
        s += 1;
    }
    t
};

const FIXED_DIST5_LUT: [u16; 32] = {
    let mut t = [0u16; 32];
    let mut d = 0usize;
    while d < 32 {
        t[d] = rev_bits(d as u32, 5);
        d += 1;
    }
    t
};

const FIXED_LEN_LUT: [(u16, u8, u8); 259] = {
    const LEN_BASE: [u16; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99,
        115, 131, 163, 195, 227, 258,
    ];
    const LEN_EXTRA: [u8; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ];
    let mut t = [(0u16, 0u8, 0u8); 259];
    let mut len = 3usize;
    while len <= 258 {
        let mut li = 0usize;
        while li + 1 < 29 && (LEN_BASE[li + 1] as usize) <= len {
            li += 1;
        }
        t[len] = (257 + li as u16, LEN_EXTRA[li], (len - LEN_BASE[li] as usize) as u8);
        len += 1;
    }
    t
};

#[inline(always)]
fn match_len_word(raw: &[u8], i: usize, dist: usize, max_len: usize) -> usize {
    let src = i - dist;
    let mut l = 3usize;
    if dist >= 8 {
        while l + 8 <= max_len {
            let a = u64::from_ne_bytes(
                raw[i + l..i + l + 8]
                    .try_into()
                    .expect("slice length is 8 bytes"),
            );
            let b = u64::from_ne_bytes(
                raw[src + l..src + l + 8]
                    .try_into()
                    .expect("slice length is 8 bytes"),
            );
            if a != b {
                let diff = a ^ b;
                #[cfg(target_endian = "little")]
                let eq = (diff.trailing_zeros() >> 3) as usize;
                #[cfg(target_endian = "big")]
                let eq = (diff.leading_zeros() >> 3) as usize;
                return l + eq;
            }
            l += 8;
        }
    } else if dist == 1 {
        let b0 = raw[i];
        let pat = u64::from_ne_bytes([b0; 8]);
        while l + 8 <= max_len {
            let a = u64::from_ne_bytes(
                raw[i + l..i + l + 8]
                    .try_into()
                    .expect("slice length is 8 bytes"),
            );
            if a != pat {
                let diff = a ^ pat;
                #[cfg(target_endian = "little")]
                let eq = (diff.trailing_zeros() >> 3) as usize;
                #[cfg(target_endian = "big")]
                let eq = (diff.leading_zeros() >> 3) as usize;
                return l + eq;
            }
            l += 8;
        }
    }
    while l < max_len && raw[i + l] == raw[src + l] {
        l += 1;
    }
    l
}

#[inline(always)]
fn dist_code_fast(dist: usize) -> (u32, u8, u32) {
    // Exact O(1) RFC 1951 distance code via leading_zeros (for dist in 1..=32768)
    let d = (dist - 1) as u32;
    if d < 4 {
        (d, 0, 0)
    } else {
        let msb = 31 - d.leading_zeros();
        let extra = (msb - 1) as u8;
        let code = (msb << 1) + ((d >> extra) & 1);
        let rem = d & ((1u32 << extra) - 1);
        (code, extra, rem)
    }
}

struct BitWriter {
    out: Vec<u8>,
    bitbuf: u64,
    bitcnt: u8,
}

impl BitWriter {
    fn new(cap: usize) -> Self {
        Self {
            out: Vec::with_capacity(cap),
            bitbuf: 0,
            bitcnt: 0,
        }
    }
    #[inline(always)]
    fn write_bits_lsb(&mut self, val: u32, n: u8) {
        self.bitbuf |= (val as u64) << self.bitcnt;
        self.bitcnt += n;
        if self.bitcnt >= 32 {
            self.out.extend_from_slice(&(self.bitbuf as u32).to_le_bytes());
            self.bitbuf >>= 32;
            self.bitcnt -= 32;
        }
    }
    #[inline(always)]
    fn write_bits_msb(&mut self, val: u32, n: u8) {
        if n == 5 && val < 32 {
            self.write_bits_lsb(FIXED_DIST5_LUT[val as usize] as u32, 5);
        } else {
            self.write_bits_lsb(rev_bits(val, n) as u32, n);
        }
    }
    #[inline(always)]
    fn write_fixed_lit(&mut self, sym: u16) {
        let (code, bits) = FIXED_LIT_LUT[sym as usize];
        self.write_bits_lsb(code as u32, bits);
    }
    #[inline(always)]
    fn write_match(&mut self, len: usize, dist: usize) {
        let (sym, l_extra, l_rem) = FIXED_LEN_LUT[len];
        self.write_fixed_lit(sym);
        if l_extra > 0 {
            self.write_bits_lsb(l_rem as u32, l_extra);
        }
        let (di, d_extra, d_rem) = dist_code_fast(dist);
        self.write_bits_msb(di, 5);
        if d_extra > 0 {
            self.write_bits_lsb(d_rem, d_extra);
        }
    }
    fn finish(mut self) -> Vec<u8> {
        while self.bitcnt >= 8 {
            self.out.push((self.bitbuf & 0xFF) as u8);
            self.bitbuf >>= 8;
            self.bitcnt -= 8;
        }
        if self.bitcnt > 0 {
            self.out.push((self.bitbuf & 0xFF) as u8);
        }
        self.out
    }
}

/// Zero-dependency pure-Rust L1-streaming PNG encoder (2-row ring buffer = ~3 KB instead of 786 KB!).
/// Combines PNG Sub-filter + RFC 1951 Fixed-Huffman LZ77/RLE + incremental Adler-32 in one L1-hot pass.
fn encode_png_rgb(w: u32, h: u32, rgb: &[u8]) -> Vec<u8> {
    encode_png_px(w, h, rgb, 3)
}

/// Encode an 8-bit RGB raster (row-major, top row first) as PNG bytes.
pub fn encode_png_rgb_bytes(w: u32, h: u32, rgb: &[u8]) -> Vec<u8> {
    encode_png_px(w, h, rgb, 3)
}

/// Encode an 8-bit RGBA raster (row-major, top row first, straight alpha) as PNG bytes.
pub fn encode_png_rgba(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    encode_png_px(w, h, rgba, 4)
}

/// Pictures of one size in one picture, two in a row, or three when there are more than four.
pub fn contact_sheet(pngs: &[Vec<u8>]) -> Result<Vec<u8>, String> {
    let all = pngs.iter().map(|p| crate::image::decode_image(p)).collect::<Result<Vec<_>, _>>()?;
    let Some((w, h)) = all.first().map(|p| (p.width, p.height)) else { return Err("no pictures to put together".into()) };
    if all.iter().any(|p| (p.width, p.height) != (w, h)) {
        return Err("the pictures of one sheet need one size".into());
    }
    let across = if all.len() > 4 { 3 } else { all.len().min(2) };
    let (wide, high) = (w * across, h * all.len().div_ceil(across));
    let mut out = vec![0u8; wide * high * 4];
    for (k, p) in all.iter().enumerate() {
        let (x, y) = (k % across * w, k / across * h);
        for (row, line) in p.rgba.chunks_exact(w * 4).enumerate() {
            let at = ((y + row) * wide + x) * 4;
            out[at..at + w * 4].copy_from_slice(line);
        }
    }
    Ok(encode_png_rgba(wide as u32, high as u32, &out))
}

/// Encode an 8-bit greyscale raster as PNG bytes.
pub fn encode_png_grey(w: u32, h: u32, grey: &[u8]) -> Vec<u8> {
    encode_png_px(w, h, grey, 1)
}

/// Greyscale with 16 bits, for heights: 65,536 steps instead of 256.
pub fn encode_png_grey16(w: u32, h: u32, grey: &[u16]) -> Vec<u8> {
    let bytes: Vec<u8> = grey.iter().flat_map(|g| g.to_be_bytes()).collect();
    encode_png_px(w, h, &bytes, 2)
}

/// `bpp` bytes per pixel: 1 grey, 2 grey with 16 bits, 3 RGB, 4 RGBA.
fn encode_png_px(w: u32, h: u32, rgb: &[u8], bpp: usize) -> Vec<u8> {
    let row_len = (w as usize) * bpp;
    let stride = 1 + row_len;
    let raw_len = (h as usize) * stride;
    let check_stride = stride <= 32768;

    let mut cur_row = vec![0u8; stride];
    let mut prev_row = vec![0u8; stride];

    let mut bw = BitWriter::new(raw_len / 6 + 64);
    bw.out.push(0x78); // zlib CMF
    bw.out.push(0x01); // zlib FLG (0x7801 % 31 == 0)
    bw.write_bits_lsb(1, 1); // BFINAL = 1
    bw.write_bits_lsb(1, 2); // BTYPE = 01 (Fixed Huffman)

    const ADLER_MOD: u32 = 65521;
    let mut s1 = 1u32;
    let mut s2 = 0u32;

    for y in 0..(h as usize) {
        // 1. Sub-filter scanline into L1-resident `cur_row`
        cur_row[0] = 1u8;
        let off = y * row_len;
        let src_row = &rgb[off..off + row_len];
        cur_row[1..1 + bpp].copy_from_slice(&src_row[0..bpp]);
        for ((d, &cur), &left) in cur_row[1 + bpp..]
            .iter_mut()
            .zip(&src_row[bpp..])
            .zip(&src_row[..row_len - bpp])
        {
            *d = cur.wrapping_sub(left);
        }

        // 2. Incremental 8x-unrolled Adler-32 directly from L1 cache
        for chunk in cur_row.chunks(5552) {
            let mut iter = chunk.chunks_exact(8);
            for c in &mut iter {
                let b0 = c[0] as u32;
                let b1 = c[1] as u32;
                let b2 = c[2] as u32;
                let b3 = c[3] as u32;
                let b4 = c[4] as u32;
                let b5 = c[5] as u32;
                let b6 = c[6] as u32;
                let b7 = c[7] as u32;
                s2 += s1 * 8 + b0 * 8 + b1 * 7 + b2 * 6 + b3 * 5 + b4 * 4 + b5 * 3 + b6 * 2 + b7;
                s1 += b0 + b1 + b2 + b3 + b4 + b5 + b6 + b7;
            }
            for &b in iter.remainder() {
                s1 += b as u32;
                s2 += s1;
            }
            s1 %= ADLER_MOD;
            s2 %= ADLER_MOD;
        }

        // 3. Deflate `cur_row` directly from L1 cache (RLE dist=1 + prev-scanline dist=stride)
        let has_prev = y > 0 && check_stride;
        let mut i = 0usize;
        while i < stride {
            let b0 = cur_row[i];
            if b0 == 0 && i >= 1 && cur_row[i - 1] == 0 && i + 3 <= stride && cur_row[i + 1] == 0 && cur_row[i + 2] == 0 {
                let mut end = i + 3;
                while end + 8 <= stride
                    && u64::from_ne_bytes(
                        cur_row[end..end + 8]
                            .try_into()
                            .expect("slice length is 8 bytes"),
                    ) == 0
                {
                    end += 8;
                }
                while end < stride && cur_row[end] == 0 {
                    end += 1;
                }
                let mut rem = end - i;
                while rem >= 258 {
                    bw.write_match(258, 1);
                    rem -= 258;
                }
                if rem >= 3 {
                    bw.write_match(rem, 1);
                } else {
                    for _ in 0..rem {
                        bw.write_fixed_lit(0);
                    }
                }
                i = end;
                continue;
            }
            let max_len = (stride - i).min(258);
            if max_len >= 3 {
                let b1 = cur_row[i + 1];
                let b2 = cur_row[i + 2];
                if i >= 1 && b0 == cur_row[i - 1] && b0 == b1 && b0 == b2 {
                    let l = match_len_word(&cur_row, i, 1, max_len);
                    bw.write_match(l, 1);
                    i += l;
                    continue;
                }
                if has_prev && prev_row[i] == b0 && prev_row[i + 1] == b1 && prev_row[i + 2] == b2 {
                    let mut l = 3usize;
                    while l + 8 <= max_len {
                        let a = u64::from_ne_bytes(
                            cur_row[i + l..i + l + 8]
                                .try_into()
                                .expect("slice length is 8 bytes"),
                        );
                        let b = u64::from_ne_bytes(
                            prev_row[i + l..i + l + 8]
                                .try_into()
                                .expect("slice length is 8 bytes"),
                        );
                        if a != b {
                            let diff = a ^ b;
                            #[cfg(target_endian = "little")]
                            let eq = (diff.trailing_zeros() >> 3) as usize;
                            #[cfg(target_endian = "big")]
                            let eq = (diff.leading_zeros() >> 3) as usize;
                            l += eq;
                            break;
                        }
                        l += 8;
                    }
                    while l < max_len && cur_row[i + l] == prev_row[i + l] {
                        l += 1;
                    }
                    bw.write_match(l, stride);
                    i += l;
                    continue;
                }
            }
            bw.write_fixed_lit(b0 as u16);
            i += 1;
        }
        std::mem::swap(&mut prev_row, &mut cur_row);
    }

    bw.write_fixed_lit(256); // End of block
    let mut zlib = bw.finish();
    let adler = (s2 << 16) | s1;
    zlib.extend_from_slice(&adler.to_be_bytes());

    let mut png = Vec::with_capacity(zlib.len() + 64);
    png.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]); // PNG signature

    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&w.to_be_bytes());
    ihdr[4..8].copy_from_slice(&h.to_be_bytes());
    ihdr[8] = if bpp == 2 { 16 } else { 8 }; // bit depth
    ihdr[9] = match bpp { 4 => 6, 1 | 2 => 0, _ => 2 }; // 6 = RGBA, 0 = greyscale, 2 = truecolor RGB
    ihdr[10] = 0; // compression
    ihdr[11] = 0; // filter
    ihdr[12] = 0; // interlace
    write_png_chunk(&mut png, b"IHDR", &ihdr);
    write_png_chunk(&mut png, b"IDAT", &zlib);
    write_png_chunk(&mut png, b"IEND", &[]);
    png
}

fn write_png_chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(tag);
    out.extend_from_slice(data);
    let crc = crc32(tag, data);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// Render a crisp vector 1200x900 orthographic + isometric SVG technical blueprint into a String
/// (using metres for dimension labels).
pub fn render_blueprint_svg_string(mesh: &PolyMesh, title: &str) -> Result<String, String> {
    render_blueprint_svg_string_with_unit(mesh, title, crate::units::Unit::Meter)
}

/// Render a crisp vector 1200x900 orthographic + isometric SVG technical blueprint into a String,
/// labeling dimensions and volume with `unit`.
pub fn render_blueprint_svg_string_with_unit(
    mesh: &PolyMesh,
    title: &str,
    unit: crate::units::Unit,
) -> Result<String, String> {
    let unit_sym = unit.symbol();
    if mesh.faces.is_empty() || mesh.verts.is_empty() {
        return Err("cannot draw blueprint of empty mesh".into());
    }
    let inv = crate::invariants::MeshInvariants::compute(mesh);
    let bb = mesh.aabb();
    let sz = bb.size();

    // Collect crisp feature edges in deterministic lexicographic order (dihedral > 22 deg or boundary)
    let face_normals: Vec<Vec3> = (0..mesh.faces.len()).map(|fi| mesh.face_normal(fi)).collect();
    let mut edge_runs: Vec<(u64, u32)> = Vec::with_capacity(mesh.faces.len() * 4);
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = f.verts.len();
        for i in 0..n {
            let u = f.verts[i];
            let v = f.verts[(i + 1) % n];
            if u != v {
                let (lo, hi) = if u < v { (u as u64, v as u64) } else { (v as u64, u as u64) };
                edge_runs.push(((lo << 32) | hi, fi as u32));
            }
        }
    }
    edge_runs.sort_unstable_by_key(|&(k, _)| k);
    let cos_thresh = 22.0f64.to_radians().fcos();
    let mut feature_edges: Vec<(Vec3, Vec3)> = Vec::new();
    let mut ei = 0usize;
    while ei < edge_runs.len() {
        let key = edge_runs[ei].0;
        let mut ej = ei + 1;
        while ej < edge_runs.len() && edge_runs[ej].0 == key {
            ej += 1;
        }
        if ej - ei != 2 || face_normals[edge_runs[ei].1 as usize].dot(face_normals[edge_runs[ei + 1].1 as usize]) < cos_thresh {
            let u = (key >> 32) as usize;
            let v = (key & 0xFFFF_FFFF) as usize;
            feature_edges.push((mesh.verts[u], mesh.verts[v]));
        }
        ei = ej;
    }

    let w = 1200.0f64;
    let h = 900.0f64;
    let mut svg = String::with_capacity(feature_edges.len() * 140 + 4096);
    svg.push_str(&format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="1200" height="900">
<rect width="{w}" height="{h}" fill="#f8fafc"/>
<rect x="20" y="20" width="1160" height="860" fill="none" stroke="#1e293b" stroke-width="2"/>
<line x1="600" y1="20" x2="600" y2="880" stroke="#cbd5e1" stroke-width="1" stroke-dasharray="6,4"/>
<line x1="20" y1="450" x2="1180" y2="450" stroke="#cbd5e1" stroke-width="1" stroke-dasharray="6,4"/>
<defs><marker id="arr" viewBox="0 0 10 10" refX="5" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse"><path d="M 0 1 L 10 5 L 0 9 z" fill="#2563eb"/></marker></defs>
"##
    ));

    type BlueprintView<'a> = (&'a str, OrthoCam, (f64, f64, f64, f64), Option<(f64, f64)>);
    let views: [BlueprintView<'_>; 4] = [
        ("FRONT (X-Z)", OrthoCam::from_dir(Vec3::new(0.0, 1.0, 0.0), Vec3::Z), (20.0, 20.0, 580.0, 430.0), Some((sz.x, sz.z))),
        ("RIGHT (Y-Z)", OrthoCam::from_dir(Vec3::new(-1.0, 0.0, 0.0), Vec3::Z), (600.0, 20.0, 580.0, 430.0), Some((sz.y, sz.z))),
        ("TOP (X-Y)", OrthoCam::from_dir(Vec3::new(0.0, 0.0, -1.0), Vec3::Y), (20.0, 450.0, 580.0, 430.0), Some((sz.x, sz.y))),
        ("ISOMETRIC 3/4", OrthoCam::from_dir(Vec3::new(-1.0, 1.0, -0.78), Vec3::Z), (600.0, 450.0, 580.0, 340.0), None),
    ];

    for (label, cam, (vx, vy, vw, vh), dims) in &views {
        let (u_min, u_max, v_min, v_max, _, _) = project_view_bounds(&mesh.verts, cam);
        let u_mid = 0.5 * (u_min + u_max);
        let v_mid = 0.5 * (v_min + v_max);
        let u_span = (u_max - u_min).fmax(1e-4);
        let v_span = (v_max - v_min).fmax(1e-4);
        let avail_w = if dims.is_some() { vw - 120.0 } else { vw - 50.0 };
        let avail_h = if dims.is_some() { vh - 105.0 } else { vh - 60.0 };
        let scale = (avail_w.fmax(40.0) / u_span).fmin(avail_h.fmax(40.0) / v_span);
        let cx = vx + if dims.is_some() { 0.46 * vw } else { 0.5 * vw };
        let cy = vy + if dims.is_some() { 0.48 * vh } else { 0.52 * vh };

        svg.push_str(&format!(
            r##"<text x="{:.1}" y="{:.1}" font-family="ui-monospace, Menlo, monospace" font-size="13" font-weight="700" fill="#475569">{label}</text>"##,
            vx + 16.0,
            vy + 26.0
        ));
        svg.push('\n');

        let mut min_x = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_y = f64::NEG_INFINITY;

        svg.push_str(r##"<g stroke="#0f172a" stroke-width="1.35" stroke-linecap="round">"##);
        for &(a, b) in &feature_edges {
            let x0 = cx + (a.dot(cam.right) - u_mid) * scale;
            let y0 = cy - (a.dot(cam.up) - v_mid) * scale;
            let x1 = cx + (b.dot(cam.right) - u_mid) * scale;
            let y1 = cy - (b.dot(cam.up) - v_mid) * scale;
            min_x = min_x.fmin(x0).fmin(x1);
            max_x = max_x.fmax(x0).fmax(x1);
            min_y = min_y.fmin(y0).fmin(y1);
            max_y = max_y.fmax(y0).fmax(y1);
            if (x1 - x0).fhypot(y1 - y0) > 0.3 {
                svg.push_str(&format!(
                    r#"<line x1="{x0:.2}" y1="{y0:.2}" x2="{x1:.2}" y2="{y1:.2}"/>"#
                ));
            }
        }
        svg.push_str("</g>\n");

        // Automatic engineering dimension callouts on orthographic views
        if let Some((dim_h, dim_v)) = dims {
            if min_x.is_finite() {
                let dy = max_y + 24.0;
                svg.push_str(&format!(
                    r##"<g stroke="#2563eb" stroke-width="1.1" fill="#2563eb" font-family="ui-monospace, Menlo, monospace" font-size="12">
<line x1="{min_x:.1}" y1="{max_y:.1}" x2="{min_x:.1}" y2="{:.1}" stroke-opacity="0.45"/>
<line x1="{max_x:.1}" y1="{max_y:.1}" x2="{max_x:.1}" y2="{:.1}" stroke-opacity="0.45"/>
<line x1="{min_x:.1}" y1="{dy:.1}" x2="{max_x:.1}" y2="{dy:.1}" marker-start="url(#arr)" marker-end="url(#arr)"/>
<text x="{:.1}" y="{:.1}" text-anchor="middle" stroke="none">{dim_h:.3} {unit_sym}</text>
"##,
                    dy + 5.0, dy + 5.0, 0.5 * (min_x + max_x), dy + 16.0
                ));
                let dx = max_x + 24.0;
                svg.push_str(&format!(
                    r##"<line x1="{max_x:.1}" y1="{min_y:.1}" x2="{:.1}" y2="{min_y:.1}" stroke-opacity="0.45"/>
<line x1="{max_x:.1}" y1="{max_y:.1}" x2="{:.1}" y2="{max_y:.1}" stroke-opacity="0.45"/>
<line x1="{dx:.1}" y1="{min_y:.1}" x2="{dx:.1}" y2="{max_y:.1}" marker-start="url(#arr)" marker-end="url(#arr)"/>
<text x="{:.1}" y="{:.1}" stroke="none">{dim_v:.3} {unit_sym}</text>
</g>
"##,
                    dx + 5.0, dx + 5.0, dx + 8.0, 0.5 * (min_y + max_y) + 4.0
                ));
            }
        }
    }

    // ISO Engineering Title Block
    let wt_str = if inv.surface {
        if inv.is_valid_surface() { "OPEN SURFACE (NM=0)" } else { "NON-MANIFOLD SURFACE" }
    } else if inv.watertight && inv.non_manifold_edges == 0 {
        "WATERTIGHT (NM=0)"
    } else {
        "NON-MANIFOLD"
    };
    let esc_title = title.replace('&', "&amp;").replace('<', "&lt;");
    let version = env!("CARGO_PKG_VERSION");
    svg.push_str(&format!(
        r##"<g font-family="ui-monospace, Menlo, monospace">
<rect x="615" y="795" width="555" height="75" fill="#ffffff" stroke="#1e293b" stroke-width="1.5"/>
<line x1="615" y1="825" x2="1170" y2="825" stroke="#1e293b" stroke-width="1"/>
<line x1="900" y1="825" x2="900" y2="870" stroke="#1e293b" stroke-width="1"/>
<text x="628" y="815" font-size="14" font-weight="700" fill="#0f172a">PART: {esc_title}</text>
<text x="1158" y="815" text-anchor="end" font-size="12" font-weight="700" fill="#2563eb">MARMOR v{version} CAD</text>
<text x="628" y="844" font-size="11" fill="#334155">SIZE: {:.3} x {:.3} x {:.3} {unit_sym}</text>
<text x="628" y="861" font-size="11" fill="#334155">VOL:  {:.4} {unit_sym}^3  |  GENUS: {}</text>
<text x="912" y="844" font-size="11" fill="#334155">MESH: V={} F={}</text>
<text x="912" y="861" font-size="11" font-weight="700" fill="#059669">{wt_str}</text>
</g>
</svg>
"##,
        sz.x, sz.y, sz.z, inv.volume, inv.genus, inv.verts, inv.faces
    ));
    Ok(svg)
}

/// Export a crisp vector 1200x900 orthographic + isometric SVG technical blueprint to disk (in metres).
pub fn write_blueprint_svg(mesh: &PolyMesh, title: &str, path: &Path) -> Result<(), String> {
    write_blueprint_svg_with_unit(mesh, title, path, crate::units::Unit::Meter)
}

/// Export a crisp vector 1200x900 orthographic + isometric SVG technical blueprint to disk,
/// labeling dimensions and volume with `unit`.
pub fn write_blueprint_svg_with_unit(
    mesh: &PolyMesh,
    title: &str,
    path: &Path,
    unit: crate::units::Unit,
) -> Result<(), String> {
    let svg = render_blueprint_svg_string_with_unit(mesh, title, unit)?;
    let f = File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
    let mut bw = BufWriter::new(f);
    bw.write_all(svg.as_bytes()).map_err(|e| e.to_string())?;
    bw.flush().map_err(|e| e.to_string())
}

const fn make_crc32_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            if c & 1 != 0 {
                c = 0xEDB8_8320 ^ (c >> 1);
            } else {
                c >>= 1;
            }
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
}

const CRC32_TABLE: [u32; 256] = make_crc32_table();

fn crc32(tag: &[u8; 4], data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in tag.iter().chain(data.iter()) {
        crc = CRC32_TABLE[((crc ^ b as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
}

// ------------------------------------------------------------------------------------------------
// Measured (pixel-registered) orthographic camera
// ------------------------------------------------------------------------------------------------

/// How a [`MeasuredCamera`] render paints the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MeasuredMode {
    /// Studio shading (same look as the preview renderer), measured framing.
    #[default]
    Shaded,
    /// Flat silhouette: opaque black where the model covers a pixel centre, nothing else.
    Mask,
}

impl MeasuredMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "shaded" | "shade" | "studio" => Ok(Self::Shaded),
            "mask" | "silhouette" | "sil" => Ok(Self::Mask),
            other => Err(format!("unknown render mode '{other}' (expected shaded|mask)")),
        }
    }
}

/// A deterministic orthographic camera registered to a pixel grid.
///
/// Image coordinates are continuous: pixel `(i, j)` covers `[i, i+1) x [j, j+1)` and is sampled at its centre.
/// A model point `p` lands at `px = origin_px[0] + (p . right) * px_per_unit[0]`,
/// `py = origin_px[1] - (p . up) * px_per_unit[1]` (image y grows downwards). Same arguments, same pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeasuredCamera {
    /// Model direction that increases towards image +x.
    pub right: Vec3,
    /// Model direction that increases towards image up (-y).
    pub up: Vec3,
    /// Image position (continuous px) of the model origin.
    pub origin_px: [f64; 2],
    /// Pixels per model unit along image x and y (equal for a true-scale drawing).
    pub px_per_unit: [f64; 2],
    pub width: usize,
    pub height: usize,
}

/// Largest measured image side, in pixels.
pub const MEASURED_MAX_SIDE: usize = 8192;

/// Parse an axis name such as `+x`, `-z`, `y` into a unit vector.
pub fn parse_axis(s: &str) -> Result<Vec3, String> {
    let t = s.trim().to_ascii_lowercase();
    let (sign, name) = if let Some(rest) = t.strip_prefix('-') {
        (-1.0, rest)
    } else if let Some(rest) = t.strip_prefix('+') {
        (1.0, rest)
    } else {
        (1.0, t.as_str())
    };
    match name {
        "x" => Ok(Vec3::X * sign),
        "y" => Ok(Vec3::Y * sign),
        "z" => Ok(Vec3::Z * sign),
        _ => Err(format!("bad axis '{s}' (expected +x|-x|+y|-y|+z|-z)")),
    }
}

/// Signed axis label of a principal direction (`+x`, `-z`, ...), or a short vector for anything else.
pub fn axis_label(v: Vec3) -> String {
    for (axis, name) in [(Vec3::X, "x"), (Vec3::Y, "y"), (Vec3::Z, "z")] {
        let d = v.dot(axis);
        if (d.abs() - 1.0).abs() < 1e-9 {
            return format!("{}{name}", if d > 0.0 { '+' } else { '-' });
        }
    }
    format!("({:.3},{:.3},{:.3})", v.x, v.y, v.z)
}

/// Image `(right, up)` model axes of a named orthographic view, matching the preview renderer:
/// `front` (seen from -y): +x, +z; `back` (from +y): -x, +z; `right` (from +x): +y, +z; `left` (from -x): -y, +z;
/// `top` (from +z): +x, +y; `bottom` (from -z): -x, +y.
pub fn view_axes(view: &str) -> Result<(Vec3, Vec3), String> {
    match view.trim().to_ascii_lowercase().as_str() {
        "front" | "f" => Ok((Vec3::X, Vec3::Z)),
        "back" | "b" => Ok((-Vec3::X, Vec3::Z)),
        "right" | "r" => Ok((Vec3::Y, Vec3::Z)),
        "left" | "l" => Ok((-Vec3::Y, Vec3::Z)),
        "top" | "t" => Ok((Vec3::X, Vec3::Y)),
        "bottom" => Ok((-Vec3::X, Vec3::Y)),
        other => Err(format!(
            "unknown measured view '{other}' (expected front|back|right|left|top|bottom, or explicit right/up axes)"
        )),
    }
}

impl MeasuredCamera {
    /// Camera for a named view, centred on the model point `center`, at `px_per_unit` pixels per model unit.
    pub fn from_view_center(
        view: &str,
        center: Vec3,
        px_per_unit: [f64; 2],
        width: usize,
        height: usize,
    ) -> Result<Self, String> {
        let (right, up) = view_axes(view)?;
        Self::from_axes_center(right, up, center, px_per_unit, width, height)
    }

    /// Camera from explicit image axes, centred on the model point `center`.
    pub fn from_axes_center(
        right: Vec3,
        up: Vec3,
        center: Vec3,
        px_per_unit: [f64; 2],
        width: usize,
        height: usize,
    ) -> Result<Self, String> {
        let cu = center.dot(right);
        let cv = center.dot(up);
        let cam = Self {
            right,
            up,
            origin_px: [
                0.5 * width as f64 - cu * px_per_unit[0],
                0.5 * height as f64 + cv * px_per_unit[1],
            ],
            px_per_unit,
            width,
            height,
        };
        cam.validate()?;
        Ok(cam)
    }

    /// Check axes are unit and perpendicular, scales positive and the image size sane.
    pub fn validate(&self) -> Result<(), String> {
        if (self.right.len() - 1.0).abs() > 1e-6 || (self.up.len() - 1.0).abs() > 1e-6 {
            return Err("camera right/up axes must be unit vectors".into());
        }
        if self.right.dot(self.up).abs() > 1e-6 {
            return Err(format!(
                "camera right ({}) and up ({}) axes must be perpendicular",
                axis_label(self.right),
                axis_label(self.up)
            ));
        }
        if !(self.px_per_unit[0].is_finite()
            && self.px_per_unit[1].is_finite()
            && self.px_per_unit[0] > 0.0
            && self.px_per_unit[1] > 0.0)
        {
            return Err("camera scale (px per model unit) must be positive".into());
        }
        if !(self.origin_px[0].is_finite() && self.origin_px[1].is_finite()) {
            return Err("camera origin/centre must be finite".into());
        }
        if self.width == 0 || self.height == 0 || self.width > MEASURED_MAX_SIDE || self.height > MEASURED_MAX_SIDE {
            return Err(format!(
                "measured image size {}x{} out of range (1..{MEASURED_MAX_SIDE} per side)",
                self.width, self.height
            ));
        }
        Ok(())
    }

    /// View direction (from the camera into the scene) for a right-handed screen frame.
    pub fn forward(&self) -> Vec3 {
        self.up.cross(self.right)
    }

    /// Image position (continuous px) of a model point.
    #[inline]
    pub fn project(&self, p: Vec3) -> (f64, f64) {
        (
            self.origin_px[0] + p.dot(self.right) * self.px_per_unit[0],
            self.origin_px[1] - p.dot(self.up) * self.px_per_unit[1],
        )
    }

    /// In-plane model coordinates `(u, v)` along `right` / `up` of an image position.
    #[inline]
    pub fn unproject(&self, px: f64, py: f64) -> (f64, f64) {
        (
            (px - self.origin_px[0]) / self.px_per_unit[0],
            (self.origin_px[1] - py) / self.px_per_unit[1],
        )
    }

    /// Same camera on an `n`-times finer pixel grid (pixel edges stay aligned).
    pub fn oversampled(&self, n: usize) -> Self {
        let n = n.max(1);
        let k = n as f64;
        Self {
            origin_px: [self.origin_px[0] * k, self.origin_px[1] * k],
            px_per_unit: [self.px_per_unit[0] * k, self.px_per_unit[1] * k],
            width: self.width * n,
            height: self.height * n,
            ..*self
        }
    }

    /// One-line description, e.g. `right=-x up=+z 4.66px/u origin_px=(315,260) 560x270`.
    pub fn describe(&self) -> String {
        let s = if (self.px_per_unit[0] - self.px_per_unit[1]).abs() < 1e-12 {
            format!("{}px/u", fmt_num(self.px_per_unit[0]))
        } else {
            format!("{}x{}px/u", fmt_num(self.px_per_unit[0]), fmt_num(self.px_per_unit[1]))
        };
        format!(
            "right={} up={} {s} origin_px=({},{}) {}x{}",
            axis_label(self.right),
            axis_label(self.up),
            fmt_num(self.origin_px[0]),
            fmt_num(self.origin_px[1]),
            self.width,
            self.height
        )
    }
}

/// Compact number formatting (up to 4 decimals, trailing zeros trimmed).
pub fn fmt_num(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".into()
    } else {
        s.to_string()
    }
}

/// Exact binary silhouette of `mesh` on the camera's pixel grid (1 = pixel centre covered by any triangle,
/// front- or back-facing, opaque or not). Deterministic f64 half-space test at pixel centres.
pub fn silhouette_mask(mesh: &PolyMesh, cam: &MeasuredCamera) -> Vec<u8> {
    let (w, h) = (cam.width, cam.height);
    let mut m = vec![0u8; w * h];
    if w == 0 || h == 0 {
        return m;
    }
    let proj: Vec<(f64, f64)> = mesh.verts.iter().map(|&p| cam.project(p)).collect();
    let face_tris = mesh.render_triangles();
    for (f, ft) in mesh.faces.iter().zip(&face_tris) {
        let fv = &f.verts;
        for t in ft.iter().map(|t| t.map(|k| fv[k])) {
            let (Some(&a), Some(&b), Some(&c)) = (proj.get(t[0]), proj.get(t[1]), proj.get(t[2])) else {
                continue;
            };
            fill_triangle_mask(&mut m, w, h, a, b, c);
        }
    }
    m
}

/// Fill the pixels whose centres lie inside (or on) triangle `abc` (any winding).
pub(crate) fn fill_triangle_mask(m: &mut [u8], w: usize, h: usize, a: (f64, f64), b: (f64, f64), c: (f64, f64)) {
    let area = (b.0 - a.0) * (c.1 - a.1) - (c.0 - a.0) * (b.1 - a.1);
    if !area.is_finite() || area.abs() < 1e-12 {
        return;
    }
    let s = area.signum();
    let minx = a.0.fmin(b.0).fmin(c.0);
    let maxx = a.0.fmax(b.0).fmax(c.0);
    let miny = a.1.fmin(b.1).fmin(c.1);
    let maxy = a.1.fmax(b.1).fmax(c.1);
    let x0 = (minx - 0.5).ceil().fmax(0.0) as i64;
    let x1 = (maxx - 0.5).floor().fmin(w as f64 - 1.0) as i64;
    let y0 = (miny - 0.5).ceil().fmax(0.0) as i64;
    let y1 = (maxy - 0.5).floor().fmin(h as f64 - 1.0) as i64;
    if x0 > x1 || y0 > y1 {
        return;
    }
    // Edge functions with a tiny distance tolerance so shared interior edges never leave cracks.
    let edges = [(b, c), (c, a), (a, b)];
    let tol: [f64; 3] = edges.map(|(p, q)| 1e-9 * (q.0 - p.0).fhypot(q.1 - p.1).fmax(1e-12));
    for y in y0..=y1 {
        let py = y as f64 + 0.5;
        let row = y as usize * w;
        for x in x0..=x1 {
            let px = x as f64 + 0.5;
            let inside = edges
                .iter()
                .zip(&tol)
                .all(|(&(p, q), &t)| ((q.0 - p.0) * (py - p.1) - (q.1 - p.1) * (px - p.0)) * s >= -t);
            if inside {
                m[row + x as usize] = 1;
            }
        }
    }
}

/// Render `mesh` as `spec` asks: a measured or an eye camera, with its overlays.
pub fn render_spec_png_bytes(mesh: &PolyMesh, spec: &MeasuredSpec, unit: crate::units::Unit, marks: &Marks) -> Result<Vec<u8>, String> {
    let (w, h, rgba) = render_spec_rgba(mesh, spec, unit, marks)?;
    Ok(encode_spec_png(w, h, &rgba, spec.transparent))
}

/// The PNG of [`render_spec_rgba`]'s pixels: with alpha only for a transparent background.
pub(crate) fn encode_spec_png(w: usize, h: usize, rgba: &[u8], transparent: bool) -> Vec<u8> {
    if transparent {
        return encode_png_rgba(w as u32, h as u32, rgba);
    }
    let rgb: Vec<u8> = rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    encode_png_rgb(w as u32, h as u32, &rgb)
}

/// Width, height and RGBA pixels of [`render_spec_png_bytes`].
pub(crate) fn render_spec_rgba(mesh: &PolyMesh, spec: &MeasuredSpec, unit: crate::units::Unit, marks: &Marks) -> Result<(usize, usize, Vec<u8>), String> {
    if mesh.faces.is_empty() || mesh.verts.is_empty() {
        return Err("cannot render empty mesh".into());
    }
    let mut style = spec.style;
    if let Some(p) = &style.photo {
        return photo::measured(mesh, spec, p, unit);
    }
    if !style.is_plain() {
        style.prepare(mesh, unit);
    }
    let (w, h, rgb, mask, sharp) = if let Some(cam) = &spec.eye {
        let (rgb, mask, sharp) = eye::render(mesh, cam, &mut style, marks)?;
        (cam.width, cam.height, rgb, mask, Some(sharp))
    } else {
        let cam = &spec.camera;
        if style.is_plain() || spec.mode == MeasuredMode::Mask {
            return Ok((cam.width, cam.height, render_measured_rgba(mesh, cam, spec.mode, spec.transparent)?));
        }
        cam.validate()?;
        style.over = if cam.width.max(cam.height) * 2 <= MEASURED_MAX_SIDE { 2 } else { 1 };
        // Squares sized for what the picture shows, not for the whole model.
        style.fit_square_for(cam.width.max(cam.height) as f64 / cam.px_per_unit[0].fmin(cam.px_per_unit[1]));
        let big = cam.oversampled(style.over);
        let ocam = OrthoCam { right: cam.right, up: cam.up, fwd: cam.forward() };
        let frame = Framing { off_x: big.origin_px[0], off_y: big.origin_px[1], sx: big.px_per_unit[0], sy: big.px_per_unit[1] };
        let views: [ViewSpec<'_>; 1] = [("", ocam, (0, 0, big.width as i32, big.height as i32))];
        let rgb = render_views_rgb(mesh, (big.width, big.height), &views, false, Some(frame), &style, marks)?;
        (cam.width, cam.height, overlay::shrink(&rgb, big.width, big.height, style.over), silhouette_mask(mesh, cam), None)
    };
    let mut rgb = rgb;
    if !spec.transparent {
        overlay::draw_legend(&mut rgb, w, h, &style, sharp, marks);
    }
    let rgba = rgb.chunks_exact(3).zip(&mask).flat_map(|(p, &m)| [p[0], p[1], p[2], if m != 0 || !spec.transparent { 255 } else { 0 }]).collect();
    Ok((w, h, rgba))
}

/// Render `mesh` with a measured camera to straight-alpha RGBA bytes (`width * height * 4`).
/// `transparent` clears the background (alpha = silhouette); otherwise the studio gradient (shaded) or white (mask).
pub fn render_measured_rgba(
    mesh: &PolyMesh,
    cam: &MeasuredCamera,
    mode: MeasuredMode,
    transparent: bool,
) -> Result<Vec<u8>, String> {
    cam.validate()?;
    if mesh.faces.is_empty() || mesh.verts.is_empty() {
        return Err("cannot render empty mesh".into());
    }
    let (w, h) = (cam.width, cam.height);
    let mask = silhouette_mask(mesh, cam);
    let mut out = vec![0u8; w * h * 4];
    match mode {
        MeasuredMode::Mask => {
            for (px, &m) in out.chunks_exact_mut(4).zip(&mask) {
                let c = if m != 0 {
                    [0, 0, 0, 255]
                } else if transparent {
                    [0, 0, 0, 0]
                } else {
                    [255, 255, 255, 255]
                };
                px.copy_from_slice(&c);
            }
        }
        MeasuredMode::Shaded => {
            let ocam = OrthoCam { right: cam.right, up: cam.up, fwd: cam.forward() };
            let frame = Framing {
                off_x: cam.origin_px[0],
                off_y: cam.origin_px[1],
                sx: cam.px_per_unit[0],
                sy: cam.px_per_unit[1],
            };
            let views: [ViewSpec<'_>; 1] = [("", ocam, (0, 0, w as i32, h as i32))];
            let rgb = render_views_rgb(mesh, (w, h), &views, false, Some(frame), &ViewStyle::default(), &Marks::default())?;
            for ((px, src), &m) in out.chunks_exact_mut(4).zip(rgb.chunks_exact(3)).zip(&mask) {
                px[..3].copy_from_slice(src);
                px[3] = if transparent && m == 0 { 0 } else { 255 };
            }
        }
    }
    Ok(out)
}

/// [`render_measured_rgba`] encoded as PNG (RGBA when transparent, else RGB).
pub fn render_measured_png_bytes(
    mesh: &PolyMesh,
    cam: &MeasuredCamera,
    mode: MeasuredMode,
    transparent: bool,
) -> Result<Vec<u8>, String> {
    let rgba = render_measured_rgba(mesh, cam, mode, transparent)?;
    let (w, h) = (cam.width as u32, cam.height as u32);
    if transparent {
        Ok(encode_png_rgba(w, h, &rgba))
    } else {
        let rgb: Vec<u8> = rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        Ok(encode_png_rgb(w, h, &rgb))
    }
}

/// A full measured-render request: camera, paint mode and background.
#[derive(Debug, Clone, PartialEq)]
pub struct MeasuredSpec {
    pub camera: MeasuredCamera,
    pub mode: MeasuredMode,
    pub transparent: bool,
    /// Overlays named in `mode`.
    pub style: ViewStyle,
    /// A perspective camera at eye height, instead of `camera`.
    pub eye: Option<EyeCamera>,
    /// A moment of a clip, `open:0.8`; the name alone for a film.
    pub pose: Option<String>,
    /// A GIF of the clip in `pose`, or of the model turning once.
    pub film: bool,
}

/// `shaded`, `mask`, or overlays joined with `+` (`wire`, `shaded+wire`, `density=512`).
fn parse_mode(s: &str, eye: bool) -> Result<(MeasuredMode, ViewStyle), String> {
    let mut style = ViewStyle::default();
    let words: Vec<&str> = s.split('+').map(str::trim).collect();
    if let [one] = words[..] {
        if let Ok(m) = MeasuredMode::parse(one) {
            return if eye && m == MeasuredMode::Mask { Err("mode mask needs a measured camera (view + scale)".into()) } else { Ok((m, style)) };
        }
    }
    if let Some((look, clip)) = s.split_once('@') {
        return Err(format!("the moment of a clip goes with the view, not with the mode: view \"iso+{look}@{clip}\", also beside eye and look"));
    }
    for w in words.into_iter().filter(|w| !matches!(w.to_ascii_lowercase().as_str(), "shaded" | "shade" | "studio")) {
        style.add(w).map_err(|e| if e.starts_with("unknown overlay") { format!("unknown render mode '{w}' (expected shaded, mask{}, or {STYLE_NAMES})", if eye { ", blur" } else { "" }) } else { e })?;
    }
    if style.blur && !eye {
        return Err("mode blur needs an eye camera: {eye:[x,y,z], look:[x,y,z], size:[w,h]}".into());
    }
    Ok((MeasuredMode::Shaded, style))
}

fn json_f64(v: &serde_json::Value, what: &str) -> Result<f64, String> {
    v.as_f64()
        .filter(|f| f.is_finite())
        .ok_or_else(|| format!("camera {what} must be a finite number"))
}

fn json_vec(v: &serde_json::Value, n: usize, what: &str) -> Result<Vec<f64>, String> {
    let a = v
        .as_array()
        .filter(|a| a.len() == n)
        .ok_or_else(|| format!("camera {what} must be an array of {n} numbers"))?;
    a.iter().map(|x| json_f64(x, what)).collect()
}

impl MeasuredSpec {
    /// Let a camera request take the clip and the overlays of a view (`iso+wire@open:0.8`) that it
    /// does not name itself.
    pub fn take_view(cam: &mut serde_json::Map<String, serde_json::Value>, view: &str) {
        let (name, pose) = view.split_once('@').map_or((view, None), |(v, p)| (v, Some(p)));
        if let Some(p) = pose {
            cam.entry("pose").or_insert_with(|| p.into());
        }
        let over: Vec<&str> = name.split('+').skip(1).filter(|w| !w.trim().eq_ignore_ascii_case("gif")).collect();
        if !over.is_empty() {
            cam.entry("mode").or_insert_with(|| over.join("+").into());
        }
    }

    /// Parse a measured camera request, e.g.
    /// `{"view":"back","center":[0,0,30],"scale":4.66,"size":[560,270],"mode":"mask","background":"transparent"}`.
    /// Keys: `view` (front|back|right|left|top|bottom) or `right` + `up` axes (`"-x"`, `"+z"`, ...);
    /// `center` `[x,y,z]` (model point at the image centre, default origin) or `origin_px` `[px,py]`
    /// (image position of the model origin); `scale` px per model unit (number or `[sx,sy]`);
    /// `size` (number or `[w,h]`) or `width` + `height`; `mode` shaded|mask or overlays (`wire`,
    /// `tris`, `clay`, `density=512`, joined with `+`); `background` studio|white|transparent.
    /// Or a person's view: `{"eye":[x,y,z],"look":[x,y,z],"fov":60,"size":[1280,720]}`, also with
    /// mode `blur`; with mode `photo` it also takes `fstop` for a shallow focus on `look`.
    /// Both take `pose`, a moment of a clip (`"open:0.8"`), and `film`: true for a GIF of `pose`
    /// (the clip's name alone) or of the model turning once.
    pub fn from_json(v: &serde_json::Value) -> Result<Self, String> {
        let obj = v.as_object().ok_or("camera must be a JSON object")?;
        const KEYS: [&str; 18] = [
            "view", "right", "up", "center", "origin_px", "scale", "px_per_unit", "size", "width", "height", "mode",
            "background", "eye", "look", "fov", "fstop", "pose", "film",
        ];
        for k in obj.keys() {
            if !KEYS.contains(&k.as_str()) && k != "transparent" {
                return Err(format!("unknown camera key '{k}' (expected {})", KEYS.join(", ")));
            }
        }
        let (width, height) = match (obj.get("size"), obj.get("width"), obj.get("height")) {
            (Some(s), _, _) if s.is_array() => {
                let s = json_vec(s, 2, "size")?;
                (s[0], s[1])
            }
            (Some(s), _, _) => {
                let s = json_f64(s, "size")?;
                (s, s)
            }
            (None, Some(w), Some(h)) => (json_f64(w, "width")?, json_f64(h, "height")?),
            _ => return Err("camera needs size [w,h] (or width + height) in pixels".into()),
        };
        if width < 1.0 || height < 1.0 || width.fract() != 0.0 || height.fract() != 0.0 {
            return Err("camera size must be whole positive pixels".into());
        }
        let (w, h) = (width as usize, height as usize);
        let pose = obj.get("pose").map(|p| p.as_str().map(str::to_string).ok_or("camera pose must be a clip and a time, as in \"open:0.8\"")).transpose()?;
        let film = obj.get("film").map_or(Ok(false), |f| f.as_bool().ok_or("camera film must be true/false"))?;
        let has_eye = obj.contains_key("eye");
        let (mode, style) = match obj.get("mode") {
            Some(m) => parse_mode(m.as_str().ok_or("camera mode must be a string")?, has_eye)?,
            None => (MeasuredMode::Shaded, ViewStyle::default()),
        };
        let transparent = match (obj.get("background"), obj.get("transparent")) {
            (Some(b), _) => match b.as_str().map(|s| s.trim().to_ascii_lowercase()).as_deref() {
                Some("transparent" | "none" | "alpha") => true,
                Some("studio" | "white" | "opaque") => false,
                _ => return Err("camera background must be studio|white|transparent".into()),
            },
            (None, Some(t)) => t.as_bool().ok_or("camera transparent must be true/false")?,
            (None, None) => false,
        };
        if has_eye {
            if let Some(k) = ["view", "right", "up", "center", "origin_px", "scale", "px_per_unit"].iter().find(|k| obj.contains_key(**k)) {
                return Err(format!("camera {k} belongs to a measured camera; an eye camera has eye, look, fov and size"));
            }
            let point = |k: &str| -> Result<Vec3, String> {
                let v = json_vec(obj.get(k).ok_or_else(|| format!("an eye camera needs {k} [x,y,z]"))?, 3, k)?;
                Ok(Vec3::new(v[0], v[1], v[2]))
            };
            let fov_deg = obj.get("fov").map_or(Ok(crate::texel::SCREEN_FOV_DEG), |v| json_f64(v, "fov"))?;
            let fstop = obj.get("fstop").map(|v| json_f64(v, "fstop")).transpose()?;
            if fstop.is_some() && style.photo.is_none() {
                return Err("camera fstop blurs what is out of focus in a photo: add mode:\"photo\"".into());
            }
            let eye = EyeCamera { eye: point("eye")?, look: point("look")?, fov_deg, width: w, height: h, fstop };
            eye.validate()?;
            let camera = MeasuredCamera { right: Vec3::X, up: Vec3::Z, origin_px: [0.0; 2], px_per_unit: [1.0; 2], width: w, height: h };
            return Ok(Self { camera, mode, transparent, style, eye: Some(eye), pose, film });
        }
        if obj.contains_key("fstop") {
            return Err("camera fstop needs an eye camera (eye, look, fov)".into());
        }
        let (right, up) = match (obj.get("right"), obj.get("up"), obj.get("view")) {
            (Some(r), Some(u), _) => (
                parse_axis(r.as_str().ok_or("camera right must be an axis string")?)?,
                parse_axis(u.as_str().ok_or("camera up must be an axis string")?)?,
            ),
            (None, None, Some(vn)) => view_axes(vn.as_str().ok_or("camera view must be a string")?)?,
            (None, None, None) => return Err("camera needs a view (front|back|right|left|top|bottom) or right+up axes".into()),
            _ => return Err("camera needs both right and up axes".into()),
        };
        let sv = obj
            .get("scale")
            .or_else(|| obj.get("px_per_unit"))
            .ok_or("camera needs scale (pixels per model unit)")?;
        let scale = if sv.is_array() {
            let s = json_vec(sv, 2, "scale")?;
            [s[0], s[1]]
        } else {
            let s = json_f64(sv, "scale")?;
            [s, s]
        };
        let camera = if let Some(o) = obj.get("origin_px") {
            if obj.contains_key("center") {
                return Err("give camera center or origin_px, not both".into());
            }
            let o = json_vec(o, 2, "origin_px")?;
            let cam = MeasuredCamera { right, up, origin_px: [o[0], o[1]], px_per_unit: scale, width: w, height: h };
            cam.validate()?;
            cam
        } else {
            let c = match obj.get("center") {
                Some(c) => json_vec(c, 3, "center")?,
                None => vec![0.0; 3],
            };
            MeasuredCamera::from_axes_center(right, up, Vec3::new(c[0], c[1], c[2]), scale, w, h)?
        };
        Ok(Self { camera, mode, transparent, style, eye: None, pose, film })
    }

    /// One-line description for tool output.
    pub fn describe(&self) -> String {
        format!(
            "{} mode={} bg={}{}",
            self.eye.as_ref().map_or_else(|| self.camera.describe(), EyeCamera::describe),
            match self.mode {
                MeasuredMode::Shaded => self.style.describe(),
                MeasuredMode::Mask => "mask".into(),
            },
            if self.transparent { "transparent" } else { "opaque" },
            self.pose.as_ref().map_or_else(String::new, |p| format!(" pose={p}"))
        )
    }
}

#[cfg(test)]
mod raster_tests {
    use super::*;

    /// A plain smooth sphere must show no interior lines: before the per-pixel edge test, f32
    /// drift in the stepped edge functions left one-pixel background cracks between triangles
    /// that the silhouette pass outlined as stray dark dashes.
    #[test]
    fn smooth_sphere_has_no_interior_line_pixels() {
        let mut m = crate::primitives::make_sphere(1.0, 48, 24, 1);
        m.rotate_deg(180.0, 0.0, 0.0);
        let size = 700usize;
        let vp = (0, 0, size as i32, size as i32);
        let views = [("TOP", OrthoCam::from_dir(Vec3::new(0.0, 0.0, -1.0), Vec3::Y), vp)];
        let rgb = render_views_rgb(&m, (size, size), &views, false, None, &ViewStyle::default(), &Marks::default()).unwrap();
        let lum = |x: usize, y: usize| {
            let i = (y * size + x) * 3;
            (rgb[i] as i32 * 3 + rgb[i + 1] as i32 * 6 + rgb[i + 2] as i32) / 10
        };
        // The disk: pixels clearly darker than the light studio background (below the label).
        let (mut x0, mut x1, mut y0, mut y1) = (size, 0, size, 0);
        for y in 40..size {
            for x in 0..size {
                if lum(x, y) < 215 {
                    x0 = x0.min(x);
                    x1 = x1.max(x);
                    y0 = y0.min(y);
                    y1 = y1.max(y);
                }
            }
        }
        let (cx, cy) = ((x0 + x1) as f64 * 0.5, (y0 + y1) as f64 * 0.5);
        let r = (x1 - x0).min(y1 - y0) as f64 * 0.5;
        assert!(r > 200.0, "sphere disk not found (r = {r})");
        let mut bad = Vec::new();
        for y in 2..size - 2 {
            for x in 2..size - 2 {
                let d = ((x as f64 - cx).powi(2) + (y as f64 - cy).powi(2)).sqrt();
                if d > 0.92 * r {
                    continue;
                }
                let l = lum(x, y);
                let ring = [(x - 2, y), (x + 2, y), (x, y - 2), (x, y + 2), (x - 2, y - 2), (x + 2, y + 2), (x - 2, y + 2), (x + 2, y - 2)];
                let mean = ring.iter().map(|&(a, b)| lum(a, b)).sum::<i32>() / 8;
                if (l - mean).abs() > 25 {
                    bad.push((x, y, l, mean));
                }
            }
        }
        assert!(bad.is_empty(), "{} line/crack pixels inside the sphere, e.g. {:?}", bad.len(), &bad[..bad.len().min(5)]);
    }
}