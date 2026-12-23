//! Fast, 100%-safe-Rust perspective-correct 3D software rasterizer for
//! interactive 3D song art objects:
//! - CD Jewel Case
//! - Vinyl Record
//! - 3.5" Floppy Disk
//! - 3D Cube
//! - Cassette Tape
//!
//! Renders into a reusable `CANVAS_SIZE × CANVAS_SIZE` BGRA framebuffer wrapped
//! in a GPUI [`RenderImage`], with Z-buffering, perspective-correct UV mapping,
//! directional + Blinn-Phong specular lighting, procedural materials, soft drop
//! shadow, and beat-reactive rim glow.

use std::f32::consts::{PI, TAU};
use std::sync::Arc;

use gpui::{Hsla, RenderImage};

use crate::settings_store::CoverArt3DStyle;

pub const CANVAS_SIZE: usize = 256;
const TEX_SIZE: usize = 128;

/// Downsampled RGBA album artwork texture (`TEX_SIZE × TEX_SIZE`) sampled by
/// the 3D rasterizer.
#[derive(Clone)]
pub struct CoverTexture {
    width: usize,
    height: usize,
    /// Linear-ish normalized RGB `[0..=1]` stored packed for fast inner-loop lookup.
    rgb: Vec<[f32; 3]>,
}

impl CoverTexture {
    /// Extract a `TEX_SIZE × TEX_SIZE` texture from a GPUI `RenderImage` (BGRA).
    pub fn from_render_image(image: &RenderImage) -> Option<Self> {
        let bytes = image.as_bytes(0)?;
        let sz = image.size(0);
        let sw = sz.width.0.max(0) as usize;
        let sh = sz.height.0.max(0) as usize;
        if sw == 0 || sh == 0 || bytes.len() < sw * sh * 4 {
            return None;
        }
        let mut rgb = Vec::with_capacity(TEX_SIZE * TEX_SIZE);
        for y in 0..TEX_SIZE {
            let sy = (y * sh) / TEX_SIZE;
            for x in 0..TEX_SIZE {
                let sx = (x * sw) / TEX_SIZE;
                let off = (sy * sw + sx) * 4;
                // GPUI RenderImage stores BGRA.
                let b = bytes[off] as f32 / 255.0;
                let g = bytes[off + 1] as f32 / 255.0;
                let r = bytes[off + 2] as f32 / 255.0;
                rgb.push([r, g, b]);
            }
        }
        Some(Self {
            width: TEX_SIZE,
            height: TEX_SIZE,
            rgb,
        })
    }

    /// Handsome procedural fallback cover art when a track has no embedded cover.
    pub fn fallback(accent: Hsla, is_dark: bool) -> Self {
        let acc = hsla_to_rgb(accent);
        let base = if is_dark {
            [0.10, 0.11, 0.14]
        } else {
            [0.88, 0.86, 0.82]
        };
        let mut rgb = Vec::with_capacity(TEX_SIZE * TEX_SIZE);
        for y in 0..TEX_SIZE {
            let v = y as f32 / (TEX_SIZE - 1) as f32;
            for x in 0..TEX_SIZE {
                let u = x as f32 / (TEX_SIZE - 1) as f32;
                let dx = u - 0.5;
                let dy = v - 0.5;
                let r = (dx * dx + dy * dy).sqrt();
                let grad = (u * 0.45 + v * 0.55).clamp(0.0, 1.0);
                let mut c = [
                    lerp(base[0], acc[0], 0.25 + 0.45 * grad),
                    lerp(base[1], acc[1], 0.25 + 0.45 * grad),
                    lerp(base[2], acc[2], 0.25 + 0.45 * grad),
                ];
                // Subtle concentric geometric rings + center emblem.
                let ring = ((r * 24.0).sin() * 0.5 + 0.5).powf(6.0) * 0.12;
                let emblem = if (0.14..=0.22).contains(&r) {
                    0.22
                } else {
                    0.0
                };
                let boost = ring + emblem;
                c[0] = (c[0] + boost).clamp(0.0, 1.0);
                c[1] = (c[1] + boost).clamp(0.0, 1.0);
                c[2] = (c[2] + boost).clamp(0.0, 1.0);
                rgb.push(c);
            }
        }
        Self {
            width: TEX_SIZE,
            height: TEX_SIZE,
            rgb,
        }
    }

    #[inline]
    fn sample(&self, u: f32, v: f32) -> [f32; 3] {
        let u = u.clamp(0.0, 1.0);
        let v = v.clamp(0.0, 1.0);
        let fx = u * (self.width - 1) as f32;
        let fy = v * (self.height - 1) as f32;
        let x0 = (fx as usize).min(self.width - 1);
        let y0 = (fy as usize).min(self.height - 1);
        let x1 = (x0 + 1).min(self.width - 1);
        let y1 = (y0 + 1).min(self.height - 1);
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;

        let c00 = self.rgb[y0 * self.width + x0];
        let c10 = self.rgb[y0 * self.width + x1];
        let c01 = self.rgb[y1 * self.width + x0];
        let c11 = self.rgb[y1 * self.width + x1];

        [
            lerp(lerp(c00[0], c10[0], tx), lerp(c01[0], c11[0], tx), ty),
            lerp(lerp(c00[1], c10[1], tx), lerp(c01[1], c11[1], tx), ty),
            lerp(lerp(c00[2], c10[2], tx), lerp(c01[2], c11[2], tx), ty),
        ]
    }
}

#[derive(Clone, Copy, Debug)]
struct Vec3 {
    x: f32,
    y: f32,
    z: f32,
}

impl Vec3 {
    #[inline]
    const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    #[inline]
    fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }

    #[inline]
    fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }

    #[inline]
    fn scale(self, s: f32) -> Self {
        Self::new(self.x * s, self.y * s, self.z * s)
    }

    #[inline]
    fn dot(self, o: Self) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    #[inline]
    fn cross(self, o: Self) -> Self {
        Self::new(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }

    #[inline]
    fn normalize(self) -> Self {
        let len = (self.x * self.x + self.y * self.y + self.z * self.z).sqrt();
        if len > 1e-6 {
            self.scale(1.0 / len)
        } else {
            Self::new(0.0, 0.0, 1.0)
        }
    }
}

#[derive(Clone, Copy)]
struct Mat3 {
    m: [[f32; 3]; 3],
}

impl Mat3 {
    /// Combined rotation matrix `Rz(roll) * Rx(pitch) * Ry(yaw)`.
    fn from_euler(yaw: f32, pitch: f32, roll: f32) -> Self {
        let (sy, cy) = yaw.sin_cos();
        let (sp, cp) = pitch.sin_cos();
        let (sr, cr) = roll.sin_cos();

        let ry = Self {
            m: [[cy, 0.0, sy], [0.0, 1.0, 0.0], [-sy, 0.0, cy]],
        };
        let rx = Self {
            m: [[1.0, 0.0, 0.0], [0.0, cp, -sp], [0.0, sp, cp]],
        };
        let rz = Self {
            m: [[cr, -sr, 0.0], [sr, cr, 0.0], [0.0, 0.0, 1.0]],
        };
        rz.mul(rx.mul(ry))
    }

    fn mul(self, b: Self) -> Self {
        let mut out = [[0.0; 3]; 3];
        for r in 0..3 {
            for c in 0..3 {
                out[r][c] =
                    self.m[r][0] * b.m[0][c] + self.m[r][1] * b.m[1][c] + self.m[r][2] * b.m[2][c];
            }
        }
        Self { m: out }
    }

    #[inline]
    fn transform(self, v: Vec3) -> Vec3 {
        Vec3::new(
            self.m[0][0] * v.x + self.m[0][1] * v.y + self.m[0][2] * v.z,
            self.m[1][0] * v.x + self.m[1][1] * v.y + self.m[1][2] * v.z,
            self.m[2][0] * v.x + self.m[2][1] * v.y + self.m[2][2] * v.z,
        )
    }
}

#[derive(Clone, Copy)]
enum Material {
    /// Plain album cover with subtle border framing (Cube faces).
    CubeFace,
    /// Glossy acrylic CD front cover with specular reflection streak.
    CdFront,
    /// Back cover of jewel case (darkened/tinted cover art).
    CdBack,
    /// Clear ridged acrylic left hinge strip of a CD jewel case.
    CdAcrylicSpine,
    /// Iridescent silver compact disc edge peeking inside jewel case.
    CdDisc,
    /// Spinning 12" vinyl record surface (grooves + rotating circular label + spindle hole).
    VinylFace { spin: f32, back: bool },
    /// 3.5" floppy disk front face (shell + recessed sticker + notches + arrow).
    FloppyFront { shell_rgb: [f32; 3] },
    /// 3.5" floppy disk back face (shell + stainless steel circular hub).
    FloppyBack { shell_rgb: [f32; 3] },
    /// Brushed metal sliding shutter on floppy disk.
    FloppyShutter,
    /// Cassette tape front face (shell + album label + translucent window + spinning reels).
    CassetteFront { spin: f32, shell_rgb: [f32; 3] },
    /// Cassette tape back face (reverse window + spinning reels).
    CassetteBack { spin: f32, shell_rgb: [f32; 3] },
    /// Solid shaded edge/body surface.
    Solid {
        rgb: [f32; 3],
        spec: f32,
        shininess: f32,
    },
}

#[derive(Clone, Copy)]
struct Vertex {
    pos: Vec3,
    uv: [f32; 2],
}

#[derive(Clone, Copy)]
struct Tri {
    v: [Vertex; 3],
    mat: Material,
    cull_back: bool,
}

/// Parameters describing a single 3D render pass.
#[derive(Clone, Copy, Debug)]
pub struct RenderScene {
    pub style: CoverArt3DStyle,
    pub yaw: f32,
    pub pitch: f32,
    pub roll: f32,
    pub spin_angle: f32,
    pub zoom: f32,
    pub beat_pulse: f32,
    pub bass_level: f32,
    pub accent: Hsla,
    pub is_dark: bool,
}

/// Reusable 3D software rasterizer (avoids per-frame buffer allocations).
pub struct Art3DRasterizer {
    size: usize,
    /// BGRA pixels (`size * size * 4`).
    bgra: Vec<u8>,
    z_buf: Vec<f32>,
    tris: Vec<Tri>,
}

impl Default for Art3DRasterizer {
    fn default() -> Self {
        Self::new(CANVAS_SIZE)
    }
}

impl Art3DRasterizer {
    pub fn new(size: usize) -> Self {
        let size = size.max(32);
        Self {
            size,
            bgra: vec![0; size * size * 4],
            z_buf: vec![f32::INFINITY; size * size],
            tris: Vec::with_capacity(256),
        }
    }

    pub fn size(&self) -> usize {
        self.size
    }

    /// Render the scene and return a fresh GPUI [`RenderImage`].
    /// Callers must free previous frames with `cover_art_cache::drop_atlas_tile`.
    pub fn render_image(&mut self, scene: &RenderScene, cover: &CoverTexture) -> Arc<RenderImage> {
        self.render_pixels(scene, cover);
        let buf = image::RgbaImage::from_raw(self.size as u32, self.size as u32, self.bgra.clone())
            .expect("3D cover rasterizer buffer matches dimensions");
        Arc::new(RenderImage::new(vec![image::Frame::new(buf)]))
    }

    /// Render into the internal BGRA buffer (useful for unit tests without GPUI).
    pub fn render_pixels(&mut self, scene: &RenderScene, cover: &CoverTexture) -> &[u8] {
        self.bgra.fill(0);
        self.z_buf.fill(f32::INFINITY);
        self.tris.clear();

        let accent_rgb = hsla_to_rgb(scene.accent);
        self.paint_backdrop_glow_and_shadow(scene, accent_rgb);

        match scene.style {
            CoverArt3DStyle::CdJewelCase => build_cd_jewel_case(&mut self.tris),
            CoverArt3DStyle::Vinyl => build_vinyl(&mut self.tris, scene.spin_angle),
            CoverArt3DStyle::FloppyDisk => build_floppy_disk(&mut self.tris, scene.is_dark),
            CoverArt3DStyle::Cube => build_cube(&mut self.tris),
            CoverArt3DStyle::Cassette => {
                build_cassette(&mut self.tris, scene.spin_angle, scene.is_dark)
            }
        }

        let rot = Mat3::from_euler(scene.yaw, scene.pitch, scene.roll);
        // Beat-reactive scale bounce & gentle bass breathing.
        let beat_scale = 1.0 + scene.beat_pulse * 0.082 + scene.bass_level * 0.022;
        let total_scale = scene.zoom.clamp(0.75, 1.35) * beat_scale;
        let cam_dist = 3.25 - scene.beat_pulse * 0.14;
        let focal = self.size as f32 * 0.88;
        let half = self.size as f32 * 0.5;

        let light_key = Vec3::new(-0.44, -0.56, 0.70).normalize();
        let light_rim = Vec3::new(0.58, 0.34, -0.74).normalize();

        let tris_len = self.tris.len();
        for idx in 0..tris_len {
            let tri = self.tris[idx];
            let p0 = rot.transform(tri.v[0].pos.scale(total_scale));
            let p1 = rot.transform(tri.v[1].pos.scale(total_scale));
            let p2 = rot.transform(tri.v[2].pos.scale(total_scale));

            let e1 = p1.sub(p0);
            let e2 = p2.sub(p0);
            let mut normal = e1.cross(e2).normalize();
            let center = p0.add(p1).add(p2).scale(1.0 / 3.0);
            let view_vec = Vec3::new(-center.x, -center.y, cam_dist - center.z).normalize();

            if tri.cull_back && normal.dot(view_vec) < -0.02 {
                continue;
            }
            if !tri.cull_back && normal.dot(view_vec) < 0.0 {
                normal = normal.scale(-1.0);
            }

            let z0 = cam_dist - p0.z;
            let z1 = cam_dist - p1.z;
            let z2 = cam_dist - p2.z;
            if z0 < 0.25 || z1 < 0.25 || z2 < 0.25 {
                continue;
            }

            let inv_z0 = 1.0 / z0;
            let inv_z1 = 1.0 / z1;
            let inv_z2 = 1.0 / z2;

            // Screen space (+Y down).
            let sx0 = half + p0.x * focal * inv_z0;
            let sy0 = half - p0.y * focal * inv_z0;
            let sx1 = half + p1.x * focal * inv_z1;
            let sy1 = half - p1.y * focal * inv_z1;
            let sx2 = half + p2.x * focal * inv_z2;
            let sy2 = half - p2.y * focal * inv_z2;

            let area = edge_fn(sx0, sy0, sx1, sy1, sx2, sy2);
            if area.abs() < 1e-4 {
                continue;
            }
            let inv_area = 1.0 / area;

            let min_x = sx0.min(sx1).min(sx2).floor().max(0.0) as usize;
            let max_x = sx0.max(sx1).max(sx2).ceil().min((self.size - 1) as f32) as usize;
            let min_y = sy0.min(sy1).min(sy2).floor().max(0.0) as usize;
            let max_y = sy0.max(sy1).max(sy2).ceil().min((self.size - 1) as f32) as usize;

            if min_x > max_x || min_y > max_y {
                continue;
            }

            // Precompute directional + rim + specular terms for this face.
            let ndl_key = normal.dot(light_key).max(0.0);
            let ndl_rim = normal.dot(light_rim).max(0.0);
            let half_vec = light_key.add(view_vec).normalize();
            let ndh = normal.dot(half_vec).max(0.0);
            let fresnel = (1.0 - normal.dot(view_vec).abs()).clamp(0.0, 1.0).powf(2.4);

            let u0z = tri.v[0].uv[0] * inv_z0;
            let v0z = tri.v[0].uv[1] * inv_z0;
            let u1z = tri.v[1].uv[0] * inv_z1;
            let v1z = tri.v[1].uv[1] * inv_z1;
            let u2z = tri.v[2].uv[0] * inv_z2;
            let v2z = tri.v[2].uv[1] * inv_z2;

            for y in min_y..=max_y {
                let py = y as f32 + 0.5;
                let row_off = y * self.size;
                for x in min_x..=max_x {
                    let px_x = x as f32 + 0.5;
                    let w0 = edge_fn(sx1, sy1, sx2, sy2, px_x, py) * inv_area;
                    let w1 = edge_fn(sx2, sy2, sx0, sy0, px_x, py) * inv_area;
                    let w2 = 1.0 - w0 - w1;
                    if w0 < -1e-4 || w1 < -1e-4 || w2 < -1e-4 {
                        continue;
                    }

                    let inv_z = w0 * inv_z0 + w1 * inv_z1 + w2 * inv_z2;
                    let depth = 1.0 / inv_z;
                    let buf_ix = row_off + x;
                    if depth >= self.z_buf[buf_ix] {
                        continue;
                    }

                    let u = (w0 * u0z + w1 * u1z + w2 * u2z) * depth;
                    let v = (w0 * v0z + w1 * v1z + w2 * v2z) * depth;

                    let Some((rgb, alpha)) = shade_pixel(
                        tri.mat,
                        u,
                        v,
                        ndl_key,
                        ndl_rim,
                        ndh,
                        fresnel,
                        scene.beat_pulse,
                        accent_rgb,
                        cover,
                    ) else {
                        continue;
                    };

                    if alpha >= 0.98 {
                        self.z_buf[buf_ix] = depth;
                        let out_ix = buf_ix * 4;
                        self.bgra[out_ix] = to_u8(rgb[2]);
                        self.bgra[out_ix + 1] = to_u8(rgb[1]);
                        self.bgra[out_ix + 2] = to_u8(rgb[0]);
                        self.bgra[out_ix + 3] = 255;
                    } else if alpha > 0.02 {
                        // Alpha-blend translucent acrylic / window over existing buffer.
                        let out_ix = buf_ix * 4;
                        let dst_b = self.bgra[out_ix] as f32 / 255.0;
                        let dst_g = self.bgra[out_ix + 1] as f32 / 255.0;
                        let dst_r = self.bgra[out_ix + 2] as f32 / 255.0;
                        let dst_a = self.bgra[out_ix + 3] as f32 / 255.0;
                        let out_a = alpha + dst_a * (1.0 - alpha);
                        let inv_a = if out_a > 1e-4 { 1.0 / out_a } else { 0.0 };
                        let r = (rgb[0] * alpha + dst_r * dst_a * (1.0 - alpha)) * inv_a;
                        let g = (rgb[1] * alpha + dst_g * dst_a * (1.0 - alpha)) * inv_a;
                        let b = (rgb[2] * alpha + dst_b * dst_a * (1.0 - alpha)) * inv_a;
                        self.bgra[out_ix] = to_u8(b);
                        self.bgra[out_ix + 1] = to_u8(g);
                        self.bgra[out_ix + 2] = to_u8(r);
                        self.bgra[out_ix + 3] = to_u8(out_a);
                    }
                }
            }
        }

        &self.bgra
    }

    fn paint_backdrop_glow_and_shadow(&mut self, scene: &RenderScene, accent: [f32; 3]) {
        let s = self.size as f32;
        let cx = s * 0.5;
        let cy = s * 0.5;
        let shadow_cy = s * 0.86;
        let shadow_rx = s * (0.31 + scene.beat_pulse * 0.03);
        let shadow_ry = s * 0.068;
        let glow_r = s * (0.37 + scene.beat_pulse * 0.09);
        let glow_strength = (0.14 + scene.beat_pulse * 0.34 + scene.bass_level * 0.10)
            * if scene.is_dark { 1.0 } else { 0.65 };

        for y in 0..self.size {
            let yf = y as f32 + 0.5;
            let row = y * self.size;
            for x in 0..self.size {
                let xf = x as f32 + 0.5;
                let mut r = 0.0_f32;
                let mut g = 0.0_f32;
                let mut b = 0.0_f32;
                let mut a = 0.0_f32;

                // Soft beat-reactive radial halo behind the 3D object.
                let gx = (xf - cx) / glow_r;
                let gy = (yf - cy) / glow_r;
                let gd2 = gx * gx + gy * gy;
                if gd2 < 1.0 {
                    let ga = (1.0 - gd2).powf(2.4) * glow_strength;
                    r = accent[0];
                    g = accent[1];
                    b = accent[2];
                    a = ga;
                }

                // Soft elliptical ground shadow underneath.
                let sx = (xf - cx) / shadow_rx;
                let sy = (yf - shadow_cy) / shadow_ry;
                let sd2 = sx * sx + sy * sy;
                if sd2 < 1.0 {
                    let sa = (1.0 - sd2).powf(2.0) * if scene.is_dark { 0.42 } else { 0.24 };
                    let out_a = sa + a * (1.0 - sa);
                    if out_a > 1e-4 {
                        r = (r * a * (1.0 - sa)) / out_a;
                        g = (g * a * (1.0 - sa)) / out_a;
                        b = (b * a * (1.0 - sa)) / out_a;
                        a = out_a;
                    }
                }

                if a > 0.004 {
                    let ix = (row + x) * 4;
                    self.bgra[ix] = to_u8(b);
                    self.bgra[ix + 1] = to_u8(g);
                    self.bgra[ix + 2] = to_u8(r);
                    self.bgra[ix + 3] = to_u8(a);
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn shade_pixel(
    mat: Material,
    u: f32,
    v: f32,
    ndl_key: f32,
    ndl_rim: f32,
    ndh: f32,
    fresnel: f32,
    beat_pulse: f32,
    accent: [f32; 3],
    cover: &CoverTexture,
) -> Option<([f32; 3], f32)> {
    let diffuse = 0.42 + 0.62 * ndl_key;
    let rim_glow = (0.14 * ndl_rim + fresnel * (0.12 + 0.34 * beat_pulse)).clamp(0.0, 0.7);

    match mat {
        Material::CubeFace => {
            let edge = u.min(1.0 - u).min(v).min(1.0 - v);
            let base = if edge < 0.025 {
                let t = edge / 0.025;
                let tex = cover.sample(u, v);
                [
                    lerp(0.08, tex[0], t),
                    lerp(0.08, tex[1], t),
                    lerp(0.10, tex[2], t),
                ]
            } else {
                cover.sample(u, v)
            };
            let spec = ndh.powf(28.0) * (0.28 + 0.16 * beat_pulse);
            Some((combine_light(base, diffuse, spec, rim_glow, accent), 1.0))
        }
        Material::CdFront => {
            let base = cover.sample(u, v);
            // Crisp diagonal acrylic glare reflection across jewel case front.
            let diag = (u * 0.85 + v * 0.55 - 0.68).abs();
            let glare = (1.0 - (diag / 0.14).min(1.0)).powf(2.0) * 0.22;
            let border = if u < 0.022 || u > 0.978 || v < 0.022 || v > 0.978 {
                0.24
            } else {
                0.0
            };
            let spec = ndh.powf(42.0) * (0.42 + 0.18 * beat_pulse) + glare + border;
            Some((combine_light(base, diffuse, spec, rim_glow, accent), 1.0))
        }
        Material::CdBack => {
            let tex = cover.sample(1.0 - u, v);
            let base = [
                tex[0] * 0.48 + 0.05,
                tex[1] * 0.48 + 0.05,
                tex[2] * 0.50 + 0.06,
            ];
            let spec = ndh.powf(24.0) * 0.22;
            Some((
                combine_light(base, diffuse, spec, rim_glow * 0.7, accent),
                1.0,
            ))
        }
        Material::CdAcrylicSpine => {
            // Classic vertical serrated tray teeth inside clear acrylic hinge.
            let teeth = ((v * 52.0).sin() * 0.5 + 0.5).powf(2.0);
            let ridge = 0.22 + 0.24 * teeth;
            let base = [ridge, ridge + 0.02, ridge + 0.06];
            let spec = ndh.powf(36.0) * 0.55 + if u < 0.14 || u > 0.86 { 0.22 } else { 0.0 };
            Some((combine_light(base, diffuse, spec, rim_glow, accent), 0.86))
        }
        Material::CdDisc => {
            // Iridescent compact disc edge shimmer.
            let angle = (u * 6.0 + v * 5.0 + ndh * 3.0) * PI;
            let r = 0.74 + 0.22 * angle.sin();
            let g = 0.76 + 0.22 * (angle + 2.1).sin();
            let b = 0.82 + 0.18 * (angle + 4.2).sin();
            let spec = ndh.powf(48.0) * 0.65;
            Some((
                combine_light([r, g, b], diffuse, spec, rim_glow, accent),
                1.0,
            ))
        }
        Material::VinylFace { spin, back } => {
            let dx = (u - 0.5) * 2.0;
            let dy = (v - 0.5) * 2.0;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist > 1.0 || dist < 0.055 {
                return None;
            }
            // Rotate UV coords with platter spin!
            let (s, c) = if back {
                (-spin).sin_cos()
            } else {
                spin.sin_cos()
            };
            let rdx = dx * c - dy * s;
            let rdy = dx * s + dy * c;

            if dist < 0.375 {
                // Center circular album-art record label.
                let lu = (rdx / 0.75 + 0.5).clamp(0.0, 1.0);
                let lv = (rdy / 0.75 + 0.5).clamp(0.0, 1.0);
                let mut base = cover.sample(lu, lv);
                if back {
                    base = [base[0] * 0.72, base[1] * 0.72, base[2] * 0.76];
                }
                // Crisp outer rim of paper label & inner spindle ring.
                if dist > 0.355 || dist < 0.085 {
                    base = [
                        (base[0] * 0.6 + 0.32).min(1.0),
                        (base[1] * 0.6 + 0.32).min(1.0),
                        (base[2] * 0.6 + 0.32).min(1.0),
                    ];
                }
                let spec = ndh.powf(18.0) * 0.16;
                return Some((
                    combine_light(base, diffuse, spec, rim_glow * 0.6, accent),
                    1.0,
                ));
            }

            // Gleaming black vinyl with concentric micro-grooves + anisotropic sheen!
            let groove = ((dist * 135.0).sin() * 0.5 + 0.5) * 0.045;
            let track_gap = if (dist - 0.62).abs() < 0.012 || (dist - 0.81).abs() < 0.012 {
                0.03
            } else {
                0.0
            };
            let theta = dy.atan2(dx);
            // Iconic vinyl bowtie specular highlight rotating subtly with light angle.
            let aniso = (2.0 * (theta + 0.65)).cos().abs().powf(4.0);
            let spec = (ndh.powf(30.0) * 0.35 + aniso * (0.28 + 0.18 * ndl_key))
                * (1.0 + 0.25 * beat_pulse);
            let base = [
                0.055 + groove + track_gap,
                0.056 + groove + track_gap,
                0.068 + groove + track_gap,
            ];
            let outer_bevel = if dist > 0.965 { 0.14 } else { 0.0 };
            Some((
                combine_light(base, diffuse, spec + outer_bevel, rim_glow, accent),
                1.0,
            ))
        }
        Material::FloppyFront { shell_rgb } => {
            // Chamfered top-right corner of a 3.5" floppy disk.
            if u + (1.0 - v) > 1.88 {
                return None;
            }
            // Write-protect & high-density square holes in bottom corners.
            let left_hole = (0.055..=0.115).contains(&u) && (0.86..=0.92).contains(&v);
            let right_hole = (0.885..=0.945).contains(&u) && (0.86..=0.92).contains(&v);
            if left_hole || right_hole {
                return Some(([0.04, 0.04, 0.05], 0.5));
            }
            // Bottom-center adhesive album art sticker label!
            if (0.13..=0.87).contains(&u) && (0.43..=0.95).contains(&v) {
                let lu = (u - 0.13) / 0.74;
                let lv = (v - 0.43) / 0.52;
                let border = lu < 0.025 || lu > 0.975 || lv < 0.03 || lv > 0.97;
                let base = if border {
                    [0.92, 0.91, 0.89]
                } else {
                    cover.sample(lu, lv)
                };
                let spec = ndh.powf(18.0) * 0.18;
                return Some((
                    combine_light(base, diffuse, spec, rim_glow * 0.65, accent),
                    1.0,
                ));
            }
            // Recessed track behind top metal shutter.
            if (0.20..=0.78).contains(&u) && (0.0..=0.36).contains(&v) {
                let recessed = [
                    shell_rgb[0] * 0.72,
                    shell_rgb[1] * 0.72,
                    shell_rgb[2] * 0.75,
                ];
                return Some((
                    combine_light(recessed, diffuse, ndh.powf(20.0) * 0.15, rim_glow, accent),
                    1.0,
                ));
            }
            // Small embossed directional triangle arrow at top-left.
            let arrow = (0.07..=0.14).contains(&u)
                && (0.08..=0.16).contains(&v)
                && (u - 0.105).abs() < (v - 0.08) * 0.5;
            let mut base = shell_rgb;
            if arrow {
                base = [base[0] + 0.12, base[1] + 0.12, base[2] + 0.14];
            }
            let spec = ndh.powf(26.0) * 0.28;
            Some((combine_light(base, diffuse, spec, rim_glow, accent), 1.0))
        }
        Material::FloppyBack { shell_rgb } => {
            if (1.0 - u) + (1.0 - v) > 1.88 {
                return None;
            }
            // Rear stainless steel drive spindle hub.
            let dx = u - 0.5;
            let dy = v - 0.52;
            let r = (dx * dx + dy * dy).sqrt();
            if r < 0.17 {
                // Center spindle square + offset drive pin slot.
                let center_pin = dx.abs() < 0.042 && dy.abs() < 0.042;
                let drive_pin = (dx - 0.08).abs() < 0.028 && (dy + 0.04).abs() < 0.036;
                if center_pin || drive_pin {
                    return Some((
                        combine_light([0.10, 0.10, 0.12], diffuse, 0.1, 0.0, accent),
                        1.0,
                    ));
                }
                let ring = 0.72 + 0.10 * (r * 90.0).sin();
                let spec = ndh.powf(48.0) * 0.62;
                return Some((
                    combine_light([ring, ring, ring + 0.03], diffuse, spec, rim_glow, accent),
                    1.0,
                ));
            }
            let spec = ndh.powf(22.0) * 0.24;
            Some((
                combine_light(shell_rgb, diffuse, spec, rim_glow, accent),
                1.0,
            ))
        }
        Material::FloppyShutter => {
            // Dark magnetic media slot cutout on the metal shutter.
            if (0.58..=0.79).contains(&u) && (0.14..=0.86).contains(&v) {
                return Some((
                    combine_light(
                        [0.07, 0.06, 0.06],
                        diffuse,
                        ndh.powf(28.0) * 0.15,
                        0.0,
                        accent,
                    ),
                    1.0,
                ));
            }
            let brush = 0.74 + 0.06 * (v * 95.0).sin() + 0.04 * u;
            let base = [brush, brush + 0.01, brush + 0.03];
            let spec = ndh.powf(54.0) * 0.72;
            Some((combine_light(base, diffuse, spec, rim_glow, accent), 1.0))
        }
        Material::CassetteFront { spin, shell_rgb } => shade_cassette_face(
            u, v, spin, shell_rgb, false, diffuse, ndh, rim_glow, accent, cover,
        ),
        Material::CassetteBack { spin, shell_rgb } => shade_cassette_face(
            1.0 - u,
            v,
            -spin,
            shell_rgb,
            true,
            diffuse,
            ndh,
            rim_glow,
            accent,
            cover,
        ),
        Material::Solid {
            rgb,
            spec,
            shininess,
        } => {
            let s = ndh.powf(shininess) * spec;
            Some((combine_light(rgb, diffuse, s, rim_glow * 0.85, accent), 1.0))
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn shade_cassette_face(
    u: f32,
    v: f32,
    spin: f32,
    shell_rgb: [f32; 3],
    back: bool,
    diffuse: f32,
    ndh: f32,
    rim_glow: f32,
    accent: [f32; 3],
    cover: &CoverTexture,
) -> Option<([f32; 3], f32)> {
    // Translucent center tape window (`u in 0.24..0.76, v in 0.34..0.58`).
    if (0.24..=0.76).contains(&u) && (0.34..=0.58).contains(&v) {
        // Two spinning toothed reels at `(0.34, 0.46)` and `(0.66, 0.46)`.
        for (rx, spool_r) in [(0.34_f32, 0.115_f32), (0.66_f32, 0.095_f32)] {
            let dx = (u - rx) * 1.58; // aspect correction (cassette is wider than tall)
            let dy = v - 0.46;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist < 0.068 {
                let theta = dy.atan2(dx) + spin;
                if dist < 0.036 {
                    // Inner dark spindle opening with 6 teeth!
                    let tooth = (theta * 6.0).cos() > 0.35 && dist > 0.022;
                    let c = if tooth {
                        [0.92, 0.92, 0.90]
                    } else {
                        [0.07, 0.07, 0.09]
                    };
                    return Some((combine_light(c, diffuse, 0.1, 0.0, accent), 1.0));
                }
                // White plastic reel hub with radial spokes.
                let spoke = (theta * 3.0).cos() > 0.6;
                let c = if spoke {
                    [0.96, 0.96, 0.95]
                } else {
                    [0.82, 0.82, 0.80]
                };
                return Some((
                    combine_light(c, diffuse, ndh.powf(24.0) * 0.25, 0.0, accent),
                    1.0,
                ));
            }
            if dist < spool_r {
                // Wound brown magnetic tape pack!
                let stripe = 0.03 * (dist * 240.0).sin();
                let c = [0.22 + stripe, 0.12 + stripe * 0.5, 0.08];
                return Some((
                    combine_light(c, diffuse, ndh.powf(18.0) * 0.15, 0.0, accent),
                    1.0,
                ));
            }
        }
        // Dark smoky acrylic window interior with subtle tick marks.
        let tick = ((u * 40.0).sin() > 0.92) && (0.43..=0.49).contains(&v);
        let c = if tick {
            [0.65, 0.65, 0.68]
        } else {
            [0.10, 0.11, 0.14]
        };
        let glare = ndh.powf(40.0) * 0.38;
        return Some((combine_light(c, diffuse, glare, rim_glow, accent), 0.92));
    }

    // Album art paper label wrapping upper & side portions of cassette face.
    if (0.08..=0.92).contains(&u) && (0.10..=0.70).contains(&v) {
        let lu = (u - 0.08) / 0.84;
        let lv = (v - 0.10) / 0.60;
        let border = lu < 0.02 || lu > 0.98 || lv < 0.03 || lv > 0.97;
        let mut base = if border {
            [0.92, 0.90, 0.86]
        } else {
            cover.sample(lu, lv)
        };
        if back {
            base = [base[0] * 0.78, base[1] * 0.78, base[2] * 0.80];
        }
        let spec = ndh.powf(18.0) * 0.16;
        return Some((
            combine_light(base, diffuse, spec, rim_glow * 0.55, accent),
            1.0,
        ));
    }

    // Corner screws on the molded cassette shell.
    for (sx, sy) in [
        (0.055, 0.075),
        (0.945, 0.075),
        (0.055, 0.925),
        (0.945, 0.925),
    ] {
        let dx = (u - sx) * 1.58;
        let dy = v - sy;
        if dx * dx + dy * dy < 0.0012 {
            return Some((
                combine_light([0.55, 0.56, 0.60], diffuse, 0.4, 0.0, accent),
                1.0,
            ));
        }
    }

    // Raised lower trapezoid bridge contour lines.
    let in_bridge = v > 0.74 && u > (0.18 + (v - 0.74) * 0.15) && u < (0.82 - (v - 0.74) * 0.15);
    let base = if in_bridge {
        [
            shell_rgb[0] * 1.15,
            shell_rgb[1] * 1.15,
            shell_rgb[2] * 1.18,
        ]
    } else {
        shell_rgb
    };
    let spec = ndh.powf(24.0) * 0.25;
    Some((combine_light(base, diffuse, spec, rim_glow, accent), 1.0))
}

#[inline]
fn combine_light(
    base: [f32; 3],
    diffuse: f32,
    spec: f32,
    rim_glow: f32,
    accent: [f32; 3],
) -> [f32; 3] {
    [
        (base[0] * diffuse + spec + accent[0] * rim_glow).clamp(0.0, 1.0),
        (base[1] * diffuse + spec + accent[1] * rim_glow).clamp(0.0, 1.0),
        (base[2] * diffuse + spec + accent[2] * rim_glow).clamp(0.0, 1.0),
    ]
}

// ---- Geometry builders -----------------------------------------------------

fn push_quad(
    tris: &mut Vec<Tri>,
    a: Vec3,
    b: Vec3,
    c: Vec3,
    d: Vec3,
    mat: Material,
    cull_back: bool,
) {
    let va = Vertex {
        pos: a,
        uv: [0.0, 0.0],
    };
    let vb = Vertex {
        pos: b,
        uv: [1.0, 0.0],
    };
    let vc = Vertex {
        pos: c,
        uv: [1.0, 1.0],
    };
    let vd = Vertex {
        pos: d,
        uv: [0.0, 1.0],
    };
    tris.push(Tri {
        v: [va, vc, vb],
        mat,
        cull_back,
    });
    tris.push(Tri {
        v: [va, vd, vc],
        mat,
        cull_back,
    });
}

#[allow(clippy::too_many_arguments)]
fn push_box(
    tris: &mut Vec<Tri>,
    x0: f32,
    x1: f32,
    y0: f32,
    y1: f32,
    z0: f32,
    z1: f32,
    front: Material,
    back: Material,
    side: Material,
) {
    // Front (+Z) — top-left (x0, y1) -> top-right (x1, y1) -> bottom-right (x1, y0) -> bottom-left (x0, y0)
    push_quad(
        tris,
        Vec3::new(x0, y1, z1),
        Vec3::new(x1, y1, z1),
        Vec3::new(x1, y0, z1),
        Vec3::new(x0, y0, z1),
        front,
        true,
    );
    // Back (-Z)
    push_quad(
        tris,
        Vec3::new(x1, y1, z0),
        Vec3::new(x0, y1, z0),
        Vec3::new(x0, y0, z0),
        Vec3::new(x1, y0, z0),
        back,
        true,
    );
    // Right (+X)
    push_quad(
        tris,
        Vec3::new(x1, y1, z1),
        Vec3::new(x1, y1, z0),
        Vec3::new(x1, y0, z0),
        Vec3::new(x1, y0, z1),
        side,
        true,
    );
    // Left (-X)
    push_quad(
        tris,
        Vec3::new(x0, y1, z0),
        Vec3::new(x0, y1, z1),
        Vec3::new(x0, y0, z1),
        Vec3::new(x0, y0, z0),
        side,
        true,
    );
    // Top (+Y)
    push_quad(
        tris,
        Vec3::new(x0, y1, z0),
        Vec3::new(x1, y1, z0),
        Vec3::new(x1, y1, z1),
        Vec3::new(x0, y1, z1),
        side,
        true,
    );
    // Bottom (-Y)
    push_quad(
        tris,
        Vec3::new(x0, y0, z1),
        Vec3::new(x1, y0, z1),
        Vec3::new(x1, y0, z0),
        Vec3::new(x0, y0, z0),
        side,
        true,
    );
}

fn build_cd_jewel_case(tris: &mut Vec<Tri>) {
    let hw = 0.88;
    let hh = 0.78;
    let hd = 0.085;
    let spine_split = -hw + 0.17;

    let tray_edge = Material::Solid {
        rgb: [0.16, 0.17, 0.21],
        spec: 0.45,
        shininess: 36.0,
    };
    let acrylic_edge = Material::Solid {
        rgb: [0.70, 0.74, 0.80],
        spec: 0.65,
        shininess: 48.0,
    };

    // Main album cover body (right of hinge spine)
    push_box(
        tris,
        spine_split,
        hw,
        -hh,
        hh,
        -hd,
        hd,
        Material::CdFront,
        Material::CdBack,
        tray_edge,
    );
    // Iconic left transparent ridged acrylic hinge spine
    push_box(
        tris,
        -hw,
        spine_split,
        -hh,
        hh,
        -hd,
        hd,
        Material::CdAcrylicSpine,
        Material::CdAcrylicSpine,
        acrylic_edge,
    );
    // Slight iridescent silver CD disc peeking slightly out the right edge!
    let segs = 20;
    let r = 0.68;
    let cx = 0.34;
    for i in 0..segs {
        let a0 = -PI * 0.5 + PI * (i as f32 / segs as f32);
        let a1 = -PI * 0.5 + PI * ((i + 1) as f32 / segs as f32);
        let p0 = Vec3::new(cx, 0.0, 0.0);
        let p1 = Vec3::new(cx + a0.cos() * r, a0.sin() * r, 0.0);
        let p2 = Vec3::new(cx + a1.cos() * r, a1.sin() * r, 0.0);
        tris.push(Tri {
            v: [
                Vertex {
                    pos: p0,
                    uv: [0.5, 0.5],
                },
                Vertex {
                    pos: p1,
                    uv: [0.5 + a0.cos() * 0.5, 0.5 + a0.sin() * 0.5],
                },
                Vertex {
                    pos: p2,
                    uv: [0.5 + a1.cos() * 0.5, 0.5 + a1.sin() * 0.5],
                },
            ],
            mat: Material::CdDisc,
            cull_back: false,
        });
    }
}

fn build_vinyl(tris: &mut Vec<Tri>, spin: f32) {
    let segs = 44;
    let r = 0.88;
    let hd = 0.028;
    let rim_mat = Material::Solid {
        rgb: [0.11, 0.11, 0.13],
        spec: 0.55,
        shininess: 36.0,
    };

    for i in 0..segs {
        let a0 = TAU * (i as f32 / segs as f32);
        let a1 = TAU * ((i + 1) as f32 / segs as f32);
        let (s0, c0) = a0.sin_cos();
        let (s1, c1) = a1.sin_cos();

        // Front disc face (+Z)
        tris.push(Tri {
            v: [
                Vertex {
                    pos: Vec3::new(0.0, 0.0, hd),
                    uv: [0.5, 0.5],
                },
                Vertex {
                    pos: Vec3::new(c0 * r, s0 * r, hd),
                    uv: [0.5 + c0 * 0.5, 0.5 - s0 * 0.5],
                },
                Vertex {
                    pos: Vec3::new(c1 * r, s1 * r, hd),
                    uv: [0.5 + c1 * 0.5, 0.5 - s1 * 0.5],
                },
            ],
            mat: Material::VinylFace { spin, back: false },
            cull_back: true,
        });
        // Back disc face (-Z)
        tris.push(Tri {
            v: [
                Vertex {
                    pos: Vec3::new(0.0, 0.0, -hd),
                    uv: [0.5, 0.5],
                },
                Vertex {
                    pos: Vec3::new(c1 * r, s1 * r, -hd),
                    uv: [0.5 + c1 * 0.5, 0.5 - s1 * 0.5],
                },
                Vertex {
                    pos: Vec3::new(c0 * r, s0 * r, -hd),
                    uv: [0.5 + c0 * 0.5, 0.5 - s0 * 0.5],
                },
            ],
            mat: Material::VinylFace { spin, back: true },
            cull_back: true,
        });
        // Outer disc rim
        push_quad(
            tris,
            Vec3::new(c0 * r, s0 * r, hd),
            Vec3::new(c0 * r, s0 * r, -hd),
            Vec3::new(c1 * r, s1 * r, -hd),
            Vec3::new(c1 * r, s1 * r, hd),
            rim_mat,
            false,
        );
    }
}

fn build_floppy_disk(tris: &mut Vec<Tri>, is_dark: bool) {
    let hw = 0.78;
    let hh = 0.81;
    let hd = 0.055;
    let shell_rgb = if is_dark {
        [0.16, 0.19, 0.25]
    } else {
        [0.22, 0.25, 0.31]
    };
    let edge = Material::Solid {
        rgb: [
            shell_rgb[0] * 0.78,
            shell_rgb[1] * 0.78,
            shell_rgb[2] * 0.82,
        ],
        spec: 0.35,
        shininess: 24.0,
    };

    push_box(
        tris,
        -hw,
        hw,
        -hh,
        hh,
        -hd,
        hd,
        Material::FloppyFront { shell_rgb },
        Material::FloppyBack { shell_rgb },
        edge,
    );

    // Raised metallic sliding shutter perched on the upper center-left of the disk!
    let sx0 = -hw + (hw * 2.0) * 0.22;
    let sx1 = -hw + (hw * 2.0) * 0.74;
    let sy0 = hh - (hh * 2.0) * 0.35;
    let sy1 = hh + 0.008;
    let sz0 = -hd - 0.012;
    let sz1 = hd + 0.012;
    let metal_edge = Material::Solid {
        rgb: [0.76, 0.78, 0.82],
        spec: 0.65,
        shininess: 48.0,
    };
    push_box(
        tris,
        sx0,
        sx1,
        sy0,
        sy1,
        sz0,
        sz1,
        Material::FloppyShutter,
        Material::FloppyShutter,
        metal_edge,
    );
}

fn build_cube(tris: &mut Vec<Tri>) {
    let s = 0.64;
    push_box(
        tris,
        -s,
        s,
        -s,
        s,
        -s,
        s,
        Material::CubeFace,
        Material::CubeFace,
        Material::CubeFace,
    );
}

fn build_cassette(tris: &mut Vec<Tri>, spin: f32, is_dark: bool) {
    let hw = 0.94;
    let hh = 0.60;
    let hd = 0.095;
    let shell_rgb = if is_dark {
        [0.18, 0.19, 0.22]
    } else {
        [0.24, 0.25, 0.28]
    };
    let edge = Material::Solid {
        rgb: [
            shell_rgb[0] * 0.72,
            shell_rgb[1] * 0.72,
            shell_rgb[2] * 0.76,
        ],
        spec: 0.35,
        shininess: 26.0,
    };
    push_box(
        tris,
        -hw,
        hw,
        -hh,
        hh,
        -hd,
        hd,
        Material::CassetteFront { spin, shell_rgb },
        Material::CassetteBack { spin, shell_rgb },
        edge,
    );

    // Protruding lower magnetic-head trapezoid bridge (signature cassette silhouette!)
    let bx0 = -hw * 0.64;
    let bx1 = hw * 0.64;
    let by0 = -hh - 0.015;
    let by1 = -hh + 0.22;
    let bd = hd + 0.032;
    let bridge = Material::Solid {
        rgb: [
            shell_rgb[0] * 0.88,
            shell_rgb[1] * 0.88,
            shell_rgb[2] * 0.92,
        ],
        spec: 0.32,
        shininess: 24.0,
    };
    push_box(tris, bx0, bx1, by0, by1, -bd, bd, bridge, bridge, edge);
}

#[inline]
fn edge_fn(ax: f32, ay: f32, bx: f32, by: f32, cx: f32, cy: f32) -> f32 {
    (cx - ax) * (by - ay) - (cy - ay) * (bx - ax)
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn hsla_to_rgb(c: Hsla) -> [f32; 3] {
    let rgb = c.to_rgb();
    [rgb.r, rgb.g, rgb.b]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_3d_art_style_renders_non_empty_pixels_without_panicking() {
        let mut raster = Art3DRasterizer::new(128);
        let fallback = CoverTexture::fallback(gpui::hsla(0.55, 0.8, 0.55, 1.0), true);

        for style in CoverArt3DStyle::ALL {
            let scene = RenderScene {
                style,
                yaw: -0.35,
                pitch: 0.22,
                roll: 0.04,
                spin_angle: 1.1,
                zoom: 1.0,
                beat_pulse: 0.65,
                bass_level: 0.4,
                accent: gpui::hsla(0.55, 0.8, 0.55, 1.0),
                is_dark: true,
            };
            let pixels = raster.render_pixels(&scene, &fallback);
            assert_eq!(pixels.len(), 128 * 128 * 4);
            let opaque_count = pixels
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|px| px[3] > 200)
                .count();
            assert!(
                opaque_count > 1_500,
                "style {style:?} should draw substantial opaque geometry, got {opaque_count} px"
            );
        }
    }
}
