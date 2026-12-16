//! Front door of 3D song art rendering: picks the GPU when one is attached and
//! silently keeps drawing on the CPU when there is none, or when it goes away.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::RenderImage;

use super::geometry::Mesh;
use super::gpu::GpuRenderer;
use super::mesh;
use super::scene::{RenderScene, View};
use super::software;
use super::texture::CoverTexture;
use crate::settings_store::CoverArt3DStyle;

/// The CPU renderer gives up resolution while things move and gets it back once
/// the object rests.
const SOFTWARE_MOVING_SIZE: u32 = 512;

/// The slow parts of getting ready, gathered so they can run off the UI thread:
/// opening the GPU and building every model, so switching style never hitches.
pub struct Warmup {
    meshes: HashMap<CoverArt3DStyle, Arc<Mesh>>,
    gpu: Result<Box<GpuRenderer>, String>,
}

impl Warmup {
    pub fn run() -> Self {
        let meshes: HashMap<_, _> = CoverArt3DStyle::ALL
            .into_iter()
            .map(|style| (style, Arc::new(mesh::build(style))))
            .collect();
        let gpu = GpuRenderer::new().map(|mut gpu| {
            for (style, mesh) in &meshes {
                gpu.preload(*style, mesh);
            }
            Box::new(gpu)
        });
        Self { meshes, gpu }
    }
}

#[derive(Default)]
pub struct Art3DRenderer {
    meshes: HashMap<CoverArt3DStyle, Arc<Mesh>>,
    gpu: Option<Box<GpuRenderer>>,
}

impl Art3DRenderer {
    pub fn adopt(&mut self, warmup: Warmup) {
        self.meshes = warmup.meshes;
        self.gpu = match warmup.gpu {
            Ok(gpu) => {
                log::info!("3D song art: rendering on {}", gpu.name());
                Some(gpu)
            }
            Err(e) => {
                log::info!("3D song art: rendering on the CPU: {e}");
                None
            }
        };
    }

    /// Resolution a frame is drawn at when the stage asks for `wanted` pixels.
    pub fn frame_size(&self, wanted: u32, moving: bool) -> u32 {
        if self.gpu.is_none() && moving {
            wanted.min(SOFTWARE_MOVING_SIZE)
        } else {
            wanted
        }
    }

    /// Free what is only needed while the object is visible.
    pub fn hide(&mut self) {
        if let Some(gpu) = &mut self.gpu {
            gpu.release_targets();
        }
    }

    /// Straight-alpha sRGB BGRA pixels, `size * size * 4` bytes.
    pub fn render_pixels(
        &mut self,
        scene: &RenderScene,
        cover: &CoverTexture,
        size: u32,
    ) -> Vec<u8> {
        let mesh = self
            .meshes
            .entry(scene.style)
            .or_insert_with(|| Arc::new(mesh::build(scene.style)))
            .clone();
        let view = View::new(scene, &mesh.hull);
        if let Some(gpu) = &mut self.gpu {
            match gpu.render(scene, &view, &mesh, cover, size) {
                Ok(pixels) => return pixels,
                Err(e) => {
                    log::warn!("3D song art: falling back to the CPU: {e}");
                    self.gpu = None;
                }
            }
        }
        software::render(scene, &view, &mesh, cover, size)
    }

    /// Callers must free previous frames with `cover_art_cache::drop_atlas_tile`.
    pub fn render_image(
        &mut self,
        scene: &RenderScene,
        cover: &CoverTexture,
        size: u32,
    ) -> Option<Arc<RenderImage>> {
        let pixels = self.render_pixels(scene, cover, size);
        // `RenderImage` carries BGRA in an RGBA container.
        let buffer = image::RgbaImage::from_raw(size, size, pixels)?;
        Some(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::Instant;

    /// Front three-quarter, steep oblique, near edge-on, back, from above.
    const ANGLES: [(f32, f32); 5] = [
        (-0.30, 0.18),
        (0.95, 0.55),
        (1.50, 0.05),
        (3.45, 0.20),
        (0.30, 1.35),
    ];

    fn scene(style: CoverArt3DStyle, (yaw, pitch): (f32, f32)) -> RenderScene {
        RenderScene {
            style,
            yaw,
            pitch,
            roll: 0.0,
            spin_angle: 0.6,
            zoom: 1.0,
            beat_pulse: 0.2,
            bass_level: 0.1,
            accent: [0.35, 0.62, 1.0],
            is_dark: true,
        }
    }

    fn cover() -> CoverTexture {
        CoverTexture::fallback([0.95, 0.45, 0.25], true)
    }

    fn with_gpu() -> Option<Art3DRenderer> {
        let mut renderer = Art3DRenderer::default();
        renderer.adopt(Warmup::run());
        if renderer.gpu.is_none() {
            eprintln!("skipped: no usable GPU");
            return None;
        }
        Some(renderer)
    }

    fn opaque(pixels: &[u8]) -> usize {
        let pixels = pixels.as_chunks::<4>().0.iter();
        pixels.filter(|p| p[3] > 250).count()
    }

    fn check_frame(what: &str, pixels: &[u8], size: u32) {
        let side = size as usize;
        assert_eq!(pixels.len(), side * side * 4, "{what}");
        assert!(opaque(pixels) > side * side / 250, "{what} is nearly empty");
        let alpha = |x: usize, y: usize| pixels[(y * side + x) * 4 + 3];
        for i in 0..side {
            for (x, y) in [(i, 0), (i, side - 1), (0, i), (side - 1, i)] {
                assert!(alpha(x, y) < 20, "{what} is cut off at {x},{y}");
            }
        }
        // Straight alpha: faint halo pixels carry the accent, never darkened by it.
        let halo = (0..side * side)
            .map(|i| &pixels[i * 4..i * 4 + 4])
            .filter(|p| (2..12).contains(&p[3]))
            .map(|p| i32::from(p[0].max(p[1]).max(p[2])))
            .max();
        assert!(halo.is_some_and(|b| b > 200), "{what} has a dark halo");
    }

    #[test]
    fn software_renders_every_model_from_every_angle() {
        let (mut renderer, cover) = (Art3DRenderer::default(), cover());
        for style in CoverArt3DStyle::ALL {
            for angle in ANGLES {
                let pixels = renderer.render_pixels(&scene(style, angle), &cover, 160);
                check_frame(&format!("{style:?} {angle:?}"), &pixels, 160);
            }
        }
    }

    #[test]
    fn gpu_renders_every_model_from_every_angle_and_matches_the_software_path() {
        let Some(mut gpu) = with_gpu() else {
            return;
        };
        let (mut cpu, cover) = (Art3DRenderer::default(), cover());
        for style in CoverArt3DStyle::ALL {
            for angle in ANGLES {
                let what = format!("{style:?} {angle:?}");
                let pixels = gpu.render_pixels(&scene(style, angle), &cover, 256);
                assert!(gpu.gpu.is_some(), "{what}: the GPU path failed");
                check_frame(&what, &pixels, 256);
                let reference = cpu.render_pixels(&scene(style, angle), &cover, 256);
                let total: u64 = pixels
                    .iter()
                    .zip(&reference)
                    .map(|(a, b)| u64::from(a.abs_diff(*b)))
                    .sum();
                let mean = total as f64 / pixels.len() as f64;
                assert!(mean < 3.0, "{what}: renderers differ by {mean:.2} levels");
            }
        }
    }

    #[test]
    fn gpu_follows_hidpi_resizes_and_survives_being_hidden() {
        let Some(mut gpu) = with_gpu() else {
            return;
        };
        let cover = cover();
        for size in [512, 1024, 832, 1024] {
            let what = scene(CoverArt3DStyle::Cassette, ANGLES[0]);
            check_frame("resize", &gpu.render_pixels(&what, &cover, size), size);
            gpu.hide();
        }
        assert!(gpu.gpu.is_some());
    }

    #[test]
    fn artwork_colours_survive_lighting() {
        // A mid-tone cover facing the viewer must come out as itself.
        let bgra = [60u8, 110, 170, 255].repeat(64 * 64);
        let cover = CoverTexture::from_bgra(&bgra, 64, 64).expect("valid pixels");
        for mut renderer in [Some(Art3DRenderer::default()), with_gpu()]
            .into_iter()
            .flatten()
        {
            let mut scene = scene(CoverArt3DStyle::Cube, (0.0, 0.0));
            (scene.beat_pulse, scene.bass_level) = (0.0, 0.0);
            let pixels = renderer.render_pixels(&scene, &cover, 256);
            let centre = (128 * 256 + 128) * 4;
            for (got, want) in pixels[centre..centre + 3].iter().zip([60u8, 110, 170]) {
                assert!(got.abs_diff(want) < 14, "{got} instead of {want}");
            }
        }
    }

    #[test]
    fn cpu_fallback_trades_resolution_only_while_moving() {
        let renderer = Art3DRenderer::default();
        assert_eq!(renderer.frame_size(1024, true), SOFTWARE_MOVING_SIZE);
        assert_eq!(renderer.frame_size(1024, false), 1024);
    }

    /// Contact sheets for eyeballing, plus frame times:
    /// `PAWSE_ART3D_SNAPSHOTS=dir cargo test -p pawse art3d_snapshots -- --ignored --nocapture`
    #[test]
    #[ignore = "writes PNGs for visual inspection"]
    fn art3d_snapshots() {
        const SIZE: u32 = 768;
        let dir = std::env::var_os("PAWSE_ART3D_SNAPSHOTS")
            .map_or_else(std::env::temp_dir, PathBuf::from);
        let cover = cover();
        let software = Some(Art3DRenderer::default());
        for (name, renderer) in [("gpu", with_gpu()), ("cpu", software)] {
            let Some(mut renderer) = renderer else {
                continue;
            };
            for style in CoverArt3DStyle::ALL {
                for (i, angle) in ANGLES.into_iter().enumerate() {
                    let scene = scene(style, angle);
                    renderer.render_pixels(&scene, &cover, SIZE);
                    let started = Instant::now();
                    let mut pixels = renderer.render_pixels(&scene, &cover, SIZE);
                    let elapsed = started.elapsed();
                    for p in pixels.as_chunks_mut::<4>().0 {
                        p.swap(0, 2);
                    }
                    let path = dir.join(format!("{style:?}-{i}-{name}.png"));
                    image::RgbaImage::from_raw(SIZE, SIZE, pixels)
                        .expect("frame matches its size")
                        .save(&path)
                        .expect("snapshot directory is writable");
                    println!("{elapsed:>10.2?}  {}", path.display());
                }
            }
        }
    }
}
