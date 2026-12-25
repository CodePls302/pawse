//! Album artwork prepared for 3D texturing: square, up to `1024×1024`, with a
//! full mip chain filtered in linear light so it never shimmers or darkens.

use std::sync::{Arc, OnceLock};

use super::math::{Vec3, linear_to_srgb, srgb_to_linear, vec3};

pub const MAX_TEXTURE: u32 = 1024;
const FALLBACK_TEXTURE: u32 = 512;

/// One mip level, tightly packed sRGB-encoded RGBA.
#[derive(Debug)]
pub struct MipLevel {
    pub size: u32,
    pub rgba: Vec<u8>,
}

/// Cheaply clonable artwork texture.
#[derive(Clone, Debug)]
pub struct CoverTexture {
    levels: Arc<Vec<MipLevel>>,
}

impl PartialEq for CoverTexture {
    /// Identity, not content: renderers use it to skip redundant uploads.
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.levels, &other.levels)
    }
}

impl CoverTexture {
    /// Build from BGRA pixels, centre-cropping to a square.
    pub fn from_bgra(bytes: &[u8], width: u32, height: u32) -> Option<Self> {
        let pixels = u64::from(width) * u64::from(height);
        if pixels == 0 || (bytes.len() as u64) < pixels * 4 {
            return None;
        }
        Some(Self::with_base(square_base(
            bytes,
            width as usize,
            height as usize,
        )))
    }

    /// Procedural artwork for tracks without a cover. `accent` is sRGB.
    pub fn fallback(accent: [f32; 3], is_dark: bool) -> Self {
        let base = if is_dark {
            vec3(0.10, 0.11, 0.14)
        } else {
            vec3(0.88, 0.86, 0.82)
        };
        let accent = Vec3::from_array(accent);
        let size = FALLBACK_TEXTURE;
        let pixel = 1.0 / size as f32;
        let mut rgba = Vec::with_capacity((size * size * 4) as usize);
        for y in 0..size {
            let v = (y as f32 + 0.5) * pixel;
            for x in 0..size {
                let u = (x as f32 + 0.5) * pixel;
                let r = (u - 0.5).hypot(v - 0.5);
                let wash = base.lerp(accent, 0.25 + 0.45 * (u * 0.45 + v * 0.55));
                // Concentric rings around a solid emblem, with analytic edges.
                let ring = ((r * 24.0).sin() * 0.5 + 0.5).powi(6) * 0.10;
                let band = ((0.04 - (r - 0.18).abs()) / pixel + 0.5).clamp(0.0, 1.0) * 0.22;
                let c = wash.map(|c| (c + ring + band).clamp(0.0, 1.0) * 255.0 + 0.5);
                rgba.extend([c.x as u8, c.y as u8, c.z as u8, 255]);
            }
        }
        Self::with_base(MipLevel { size, rgba })
    }

    fn with_base(base: MipLevel) -> Self {
        let mut levels = vec![base];
        while let Some(last) = levels.last()
            && last.size > 1
        {
            let next = half(last);
            levels.push(next);
        }
        Self {
            levels: Arc::new(levels),
        }
    }

    pub fn levels(&self) -> &[MipLevel] {
        &self.levels
    }

    pub fn size(&self) -> u32 {
        self.levels[0].size
    }

    /// Trilinear lookup in linear light for the software renderer. `footprint` is
    /// the width of a screen pixel in `uv` units.
    pub fn sample(&self, uv: [f32; 2], footprint: f32) -> Vec3 {
        let lod = (footprint * self.size() as f32)
            .max(1.0)
            .log2()
            .min((self.levels.len() - 1) as f32);
        let fine = lod as usize;
        let near = self.levels[fine].bilinear(uv);
        let t = lod - fine as f32;
        if t < 0.01 {
            return near;
        }
        near.lerp(self.levels[fine + 1].bilinear(uv), t)
    }
}

impl MipLevel {
    fn texel(&self, x: i32, y: i32) -> Vec3 {
        let last = self.size as i32 - 1;
        let at = ((y.clamp(0, last) * self.size as i32 + x.clamp(0, last)) * 4) as usize;
        let lut = decode_table();
        vec3(
            lut[self.rgba[at] as usize],
            lut[self.rgba[at + 1] as usize],
            lut[self.rgba[at + 2] as usize],
        )
    }

    fn bilinear(&self, uv: [f32; 2]) -> Vec3 {
        let [x, y] = uv.map(|c| c.clamp(0.0, 1.0) * self.size as f32 - 0.5);
        let (x0, y0) = (x.floor(), y.floor());
        let (tx, ty) = (x - x0, y - y0);
        let (x0, y0) = (x0 as i32, y0 as i32);
        let top = self.texel(x0, y0).lerp(self.texel(x0 + 1, y0), tx);
        let bottom = self.texel(x0, y0 + 1).lerp(self.texel(x0 + 1, y0 + 1), tx);
        top.lerp(bottom, ty)
    }
}

fn decode_table() -> &'static [f32; 256] {
    static TABLE: OnceLock<[f32; 256]> = OnceLock::new();
    TABLE.get_or_init(|| std::array::from_fn(|i| srgb_to_linear(i as f32 / 255.0)))
}

fn encode(linear: f32) -> u8 {
    static TABLE: OnceLock<Vec<u8>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        (0..=u16::MAX)
            .map(|i| (linear_to_srgb(f32::from(i) / 65_535.0) * 255.0 + 0.5) as u8)
            .collect()
    });
    table[(linear.clamp(0.0, 1.0) * 65_535.0 + 0.5) as usize]
}

/// Largest centred square of a BGRA image as RGBA, area-averaged down to
/// [`MAX_TEXTURE`] when it is bigger.
fn square_base(bgra: &[u8], width: usize, height: usize) -> MipLevel {
    let side = width.min(height);
    let (left, top) = ((width - side) / 2, (height - side) / 2);
    let row = |y: usize| {
        let start = ((top + y) * width + left) * 4;
        bgra[start..start + side * 4].as_chunks::<4>().0
    };
    let size = side.min(MAX_TEXTURE as usize);
    let mut rgba = Vec::with_capacity(size * size * 4);
    if size == side {
        for y in 0..side {
            for &[b, g, r, _] in row(y) {
                rgba.extend([r, g, b, 255]);
            }
        }
    } else {
        let lut = decode_table();
        let ratio = side as f64 / size as f64;
        // Source span of every output pixel with its fractional end weights.
        let spans: Vec<(usize, Vec<f32>)> = (0..size)
            .map(|i| {
                let (lo, hi) = (i as f64 * ratio, (i + 1) as f64 * ratio);
                let first = lo as usize;
                let last = (hi.ceil() as usize).min(side);
                let weights = (first..last)
                    .map(|s| ((hi.min(s as f64 + 1.0) - lo.max(s as f64)) / ratio) as f32)
                    .collect();
                (first, weights)
            })
            .collect();
        let squeeze = |y: usize| -> Vec<Vec3> {
            let pixels = row(y);
            spans
                .iter()
                .map(|(first, weights)| {
                    let mut sum = Vec3::default();
                    for (&[b, g, r, _], &w) in pixels[*first..].iter().zip(weights) {
                        sum = sum + vec3(lut[r as usize], lut[g as usize], lut[b as usize]) * w;
                    }
                    sum
                })
                .collect()
        };
        // Neighbouring spans share at most one boundary row; keep it around.
        let mut shared: Option<(usize, Vec<Vec3>)> = None;
        let mut sums = vec![Vec3::default(); size];
        for (first, weights) in &spans {
            sums.fill(Vec3::default());
            for (k, &w) in weights.iter().enumerate() {
                let y = first + k;
                let line = match shared.take() {
                    Some((cached, line)) if cached == y => line,
                    _ => squeeze(y),
                };
                for (sum, &c) in sums.iter_mut().zip(&line) {
                    *sum = *sum + c * w;
                }
                shared = Some((y, line));
            }
            for c in &sums {
                rgba.extend([encode(c.x), encode(c.y), encode(c.z), 255]);
            }
        }
    }
    MipLevel {
        size: size as u32,
        rgba,
    }
}

/// Next mip level. Odd sizes blend three source texels so nothing shifts.
fn half(level: &MipLevel) -> MipLevel {
    let size = (level.size / 2).max(1);
    let src = level.size as i32;
    let taps: Vec<[(i32, f32); 3]> = (0..size as i32)
        .map(|i| {
            if src % 2 == 0 {
                [(i * 2, 0.5), (i * 2 + 1, 0.5), (i * 2, 0.0)]
            } else {
                let (n, t) = (size as f32, i as f32);
                let total = 2.0 * n + 1.0;
                [
                    (i * 2, (n - t) / total),
                    (i * 2 + 1, n / total),
                    (i * 2 + 2, (t + 1.0) / total),
                ]
            }
        })
        .collect();
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for ty in &taps {
        for tx in &taps {
            let mut sum = Vec3::default();
            for &(y, wy) in ty {
                for &(x, wx) in tx {
                    if wx * wy > 0.0 {
                        sum = sum + level.texel(x, y) * (wx * wy);
                    }
                }
            }
            rgba.extend([encode(sum.x), encode(sum.y), encode(sum.z), 255]);
        }
    }
    MipLevel { size, rgba }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(width: u32, height: u32, bgra: [u8; 4]) -> Vec<u8> {
        bgra.repeat((width * height) as usize)
    }

    #[test]
    fn keeps_full_resolution_and_builds_every_mip() {
        let tex = CoverTexture::from_bgra(&flat(1000, 1000, [10, 20, 30, 255]), 1000, 1000);
        let tex = tex.expect("valid pixels");
        assert_eq!(tex.size(), 1000);
        let sizes: Vec<u32> = tex.levels().iter().map(|l| l.size).collect();
        assert_eq!(sizes, [1000, 500, 250, 125, 62, 31, 15, 7, 3, 1]);
        for level in tex.levels() {
            assert_eq!(level.rgba.len() as u32, level.size * level.size * 4);
            assert!(
                level
                    .rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|&p| p == [30, 20, 10, 255])
            );
        }
    }

    #[test]
    fn oversized_covers_shrink_without_changing_their_colour() {
        let tex = CoverTexture::from_bgra(&flat(1500, 1300, [200, 90, 40, 255]), 1500, 1300);
        let tex = tex.expect("valid pixels");
        assert_eq!(tex.size(), MAX_TEXTURE);
        assert!(
            tex.levels()[0]
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|&p| p == [40, 90, 200, 255])
        );
    }

    #[test]
    fn wide_covers_are_centre_cropped() {
        let mut bytes = Vec::new();
        for _ in 0..4 {
            for x in 0..12 {
                bytes.extend(if (4..8).contains(&x) {
                    [0, 0, 255, 255]
                } else {
                    [255, 0, 0, 255]
                });
            }
        }
        let tex = CoverTexture::from_bgra(&bytes, 12, 4).expect("valid pixels");
        assert_eq!(tex.size(), 4);
        assert!(
            tex.levels()[0]
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|&p| p == [255, 0, 0, 255])
        );
    }

    #[test]
    fn mips_average_in_linear_light() {
        let checker: Vec<u8> = (0..16)
            .flat_map(|i| {
                if (i + i / 4) % 2 == 0 {
                    [255; 4]
                } else {
                    [0, 0, 0, 255]
                }
            })
            .collect();
        let tex = CoverTexture::from_bgra(&checker, 4, 4).expect("valid pixels");
        // Half the light is sRGB 188, not 128.
        assert_eq!(tex.levels()[1].rgba[0], 188);
    }

    #[test]
    fn rejects_empty_or_truncated_images() {
        assert!(CoverTexture::from_bgra(&[], 0, 0).is_none());
        assert!(CoverTexture::from_bgra(&[0; 12], 2, 2).is_none());
    }
}
