//! Scene description shared by the GPU and the software renderer: pose, camera,
//! materials and the beat-reactive backdrop.

use super::math::{Rotation, Vec3, srgb_to_linear, vec3};
use crate::settings_store::CoverArt3DStyle;

/// Render targets are square, sized in steps so window resizing does not
/// reallocate on every pixel of movement. The step also keeps every row a
/// multiple of the 256-byte alignment GPU readback requires.
pub const SIZE_STEP: u32 = 64;
pub const MIN_SIZE: u32 = 512;
pub const MAX_SIZE: u32 = 1024;

/// Framebuffer side that covers a stage of `side` logical pixels.
pub fn target_size(side: f32, scale_factor: f32) -> u32 {
    let physical = side * scale_factor;
    if !physical.is_finite() {
        return MIN_SIZE;
    }
    let physical = physical.clamp(MIN_SIZE as f32, MAX_SIZE as f32);
    (physical / SIZE_STEP as f32).ceil() as u32 * SIZE_STEP
}

/// Parameters describing a single 3D frame.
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
    /// Theme accent, sRGB-encoded.
    pub accent: [f32; 3],
    pub is_dark: bool,
}

// ---- Materials --------------------------------------------------------------

/// Shading model; the numbers are mirrored in `art3d.wgsl`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    Solid = 0,
    /// Album artwork modulated by the base colour.
    Cover = 1,
    /// Record grooves: concentric, strongly anisotropic.
    Groove = 2,
    /// Diffracting compact disc data side.
    Disc = 3,
    /// Metal brushed along object `x`.
    BrushedLinear = 4,
    /// Metal turned around the pivot.
    BrushedRadial = 5,
    /// Translucent, drawn in the second pass.
    Glass = 6,
    /// Edge-on windings of magnetic tape.
    Tape = 7,
}

macro_rules! materials {
    ($($name:ident,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u8)]
        pub enum Mat { $($name,)* }
        impl Mat {
            pub const ALL: &'static [Mat] = &[$(Mat::$name,)*];
        }
    };
}

materials! {
    Paper,
    Void,
    CoverGloss,
    CoverInsert,
    CoverLabel,
    CoverSatin,
    CoverClearcoat,
    Tray,
    Ribs,
    Acrylic,
    CdMirror,
    CdRim,
    CdHub,
    VinylSmooth,
    VinylGroove,
    FloppyShell,
    FloppyRecess,
    FloppySlider,
    Steel,
    MagneticDisc,
    Hub,
    CubeFrame,
    CassetteShell,
    CassetteBridge,
    Liner,
    WindowGlass,
    Reel,
    TapePack,
    Screw,
}

/// Uniform-array length reserved in `art3d.wgsl`.
pub const MATERIAL_SLOTS: usize = 32;

impl Mat {
    pub fn is_glass(self) -> bool {
        matches!(self, Mat::Acrylic | Mat::WindowGlass)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Material {
    pub kind: Kind,
    /// Linear base colour.
    pub base: Vec3,
    pub roughness: f32,
    pub metallic: f32,
    /// Strength of the glossy lacquer on top.
    pub coat: f32,
    /// Body opacity, only meaningful for [`Kind::Glass`].
    pub alpha: f32,
}

fn hex(rgb: u32) -> Vec3 {
    let channel = |shift: u32| srgb_to_linear(((rgb >> shift) & 0xff) as f32 / 255.0);
    vec3(channel(16), channel(8), channel(0))
}

pub fn material(mat: Mat, is_dark: bool) -> Material {
    let new = |kind, base, roughness, metallic, coat| Material {
        kind,
        base,
        roughness,
        metallic,
        coat,
        alpha: 1.0,
    };
    let solid = |base, roughness, coat| new(Kind::Solid, base, roughness, 0.0, coat);
    let cover =
        |tint: f32, roughness, coat| new(Kind::Cover, Vec3::splat(tint), roughness, 0.0, coat);
    let themed = |dark: u32, light: u32| hex(if is_dark { dark } else { light });
    match mat {
        Mat::Paper => solid(hex(0xe9e5dc), 0.75, 0.0),
        Mat::Void => solid(hex(0x0b0b0d), 0.9, 0.0),
        Mat::CoverGloss => cover(1.0, 0.85, 0.0),
        Mat::CoverInsert => cover(0.95, 0.85, 0.0),
        Mat::CoverLabel => cover(0.98, 0.6, 0.12),
        Mat::CoverSatin => cover(1.0, 0.5, 0.25),
        Mat::CoverClearcoat => cover(1.0, 0.45, 0.6),
        Mat::Tray => solid(hex(0x1d1f23), 0.42, 0.1),
        Mat::Ribs => solid(hex(0x2a2d33), 0.35, 0.2),
        Mat::Acrylic => Material {
            alpha: 0.003,
            ..new(Kind::Glass, hex(0xdfeaf2), 0.06, 0.0, 0.0)
        },
        Mat::CdMirror => new(Kind::Disc, hex(0xdfe2e8), 0.22, 1.0, 0.6),
        Mat::CdRim => new(Kind::Solid, hex(0xd2d8e2), 0.25, 0.6, 0.5),
        Mat::CdHub => new(Kind::Solid, hex(0xb9c2cd), 0.15, 0.2, 0.8),
        Mat::VinylSmooth => solid(hex(0x141416), 0.22, 0.35),
        Mat::VinylGroove => new(Kind::Groove, hex(0x111113), 0.30, 0.0, 0.0),
        Mat::FloppyShell => solid(themed(0x2b3340, 0x39434f), 0.46, 0.0),
        Mat::FloppyRecess => solid(themed(0x222934, 0x2e3741), 0.55, 0.0),
        Mat::FloppySlider => solid(themed(0x12161c, 0x1a2027), 0.5, 0.0),
        Mat::Steel => new(Kind::BrushedLinear, hex(0xc9ccd1), 0.30, 1.0, 0.0),
        Mat::MagneticDisc => solid(hex(0x2a1d17), 0.28, 0.2),
        Mat::Hub => new(Kind::BrushedRadial, hex(0xc4c7cc), 0.28, 1.0, 0.0),
        Mat::CubeFrame => solid(themed(0x17181c, 0x24262b), 0.30, 0.8),
        Mat::CassetteShell => solid(themed(0x2c2e34, 0x3a3d44), 0.40, 0.1),
        Mat::CassetteBridge => solid(themed(0x26282d, 0x33363c), 0.48, 0.0),
        Mat::Liner => solid(hex(0x1b1c20), 0.7, 0.0),
        Mat::WindowGlass => Material {
            alpha: 0.16,
            ..new(Kind::Glass, hex(0x2c3138), 0.05, 0.0, 0.0)
        },
        Mat::Reel => solid(hex(0xe4e3dd), 0.35, 0.15),
        Mat::TapePack => new(Kind::Tape, hex(0x4a2c1d), 0.34, 0.0, 0.2),
        Mat::Screw => new(Kind::BrushedRadial, hex(0xaeb2b8), 0.34, 1.0, 0.0),
    }
}

// ---- Camera -----------------------------------------------------------------

const CAMERA_DISTANCE: f32 = 6.0;
/// Canvas heights per unit of `x / z`: ±0.9 at the origin fills 72 %.
const FOCAL: f32 = 2.4;
const NEAR: f32 = 2.0;
const FAR: f32 = 12.0;
/// The object sits slightly high to leave room for its ground shadow.
const LIFT: f32 = 0.014;
/// Largest half-extent the object may reach, in canvas heights.
const MAX_EXTENT: f32 = 0.478;

/// Pose of one frame resolved into transforms and backdrop placement.
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub rotation: Rotation,
    pub scale: f32,
    /// Ground shadow ellipse: centre `y`, radii, opacity. Canvas units, `y` down.
    pub shadow: [f32; 4],
    /// Accent halo: radius and opacity.
    pub halo: [f32; 2],
}

impl View {
    pub fn new(scene: &RenderScene, hull: &[Vec3]) -> Self {
        let rotation = Rotation::from_euler(scene.yaw, scene.pitch, scene.roll);
        let beat = scene.beat_pulse.clamp(0.0, 1.0);
        let bass = scene.bass_level.clamp(0.0, 1.0);
        // Beat-reactive bounce and gentle bass breathing.
        let mut scale = scene.zoom.clamp(0.75, 1.35) * (1.0 + beat * 0.075 + bass * 0.02);
        let extent = |scale: f32| {
            let mut e = [0.0f32; 4];
            for &p in hull {
                let [x, y] = project(rotation.apply(p) * scale);
                e = [e[0].max(x), e[1].max(-x), e[2].max(y), e[3].max(-y)];
            }
            e
        };
        // Ease oversized poses back so nothing is ever cropped by the canvas.
        let mut bounds = extent(scale);
        for _ in 0..3 {
            let widest = bounds.iter().copied().fold(0.0, f32::max);
            if widest <= MAX_EXTENT {
                break;
            }
            scale *= MAX_EXTENT / widest * 0.999;
            bounds = extent(scale);
        }
        let half_width = bounds[0].max(bounds[1]);
        let shadow_ry = 0.034;
        Self {
            rotation,
            scale,
            shadow: [
                (0.5 - LIFT + bounds[3] + 0.028).min(1.0 - shadow_ry - 0.004),
                (half_width * 0.98).min(0.49),
                shadow_ry,
                if scene.is_dark { 0.50 } else { 0.30 },
            ],
            halo: [
                0.46 + beat * 0.035,
                (0.20 + beat * 0.36 + bass * 0.10) * if scene.is_dark { 1.0 } else { 0.7 },
            ],
        }
    }

    pub fn eye() -> Vec3 {
        vec3(0.0, 0.0, CAMERA_DISTANCE)
    }

    /// Canvas position (`0..=1`, `y` down) and reciprocal depth of a world point.
    pub fn to_canvas(world: Vec3) -> ([f32; 2], f32) {
        let [x, y] = project(world);
        ([0.5 + x, 0.5 - LIFT - y], 1.0 / (CAMERA_DISTANCE - world.z))
    }

    /// Column-major world-to-clip matrix (`z` in `0..=1`, `y` up).
    pub fn clip_from_world() -> [[f32; 4]; 4] {
        let f = 2.0 * FOCAL;
        let a = FAR / (FAR - NEAR);
        let shift = 2.0 * LIFT;
        [
            [f, 0.0, 0.0, 0.0],
            [0.0, f, 0.0, 0.0],
            [0.0, -shift, -a, -1.0],
            [
                0.0,
                shift * CAMERA_DISTANCE,
                a * (CAMERA_DISTANCE - NEAR),
                CAMERA_DISTANCE,
            ],
        ]
    }
}

/// Offset from the canvas centre before [`LIFT`], in canvas heights, `y` up.
fn project(p: Vec3) -> [f32; 2] {
    let w = CAMERA_DISTANCE - p.z;
    [p.x * FOCAL / w, p.y * FOCAL / w]
}

#[cfg(test)]
mod tests {
    use super::super::mesh;
    use super::*;

    #[test]
    fn material_table_fits_the_shader_array() {
        assert!(Mat::ALL.len() <= MATERIAL_SLOTS);
        for (i, &mat) in Mat::ALL.iter().enumerate() {
            assert_eq!(mat as usize, i);
            assert_eq!(mat.is_glass(), material(mat, true).kind == Kind::Glass);
        }
    }

    #[test]
    fn target_size_follows_hidpi_scale_in_quantized_steps() {
        assert_eq!(target_size(100.0, 1.0), MIN_SIZE);
        assert_eq!(target_size(400.0, 2.0), 832);
        assert_eq!(target_size(448.0, 2.0), 896);
        assert_eq!(target_size(700.0, 1.0), 704);
        assert_eq!(target_size(2000.0, 2.0), MAX_SIZE);
        assert_eq!(target_size(f32::NAN, 2.0), MIN_SIZE);
        for side in 1..1500 {
            for scale in [1.0, 1.25, 1.5, 2.0, 3.0] {
                let size = target_size(side as f32, scale);
                assert!(size.is_multiple_of(SIZE_STEP));
                assert!((MIN_SIZE..=MAX_SIZE).contains(&size));
                // Never fewer pixels than the display shows, up to the cap.
                assert!(size as f32 >= (side as f32 * scale).min(MAX_SIZE as f32));
            }
        }
    }

    #[test]
    fn no_pose_is_ever_cropped() {
        for style in CoverArt3DStyle::ALL {
            let hull = mesh::build(style).hull;
            for step in 0..60 {
                let t = step as f32;
                let scene = RenderScene {
                    style,
                    yaw: t * 0.37,
                    pitch: (t * 0.9).sin() * 1.43,
                    roll: (t * 1.7).sin() * 0.04,
                    spin_angle: 0.0,
                    zoom: 1.22,
                    beat_pulse: 1.0,
                    bass_level: 1.0,
                    accent: [0.2, 0.6, 1.0],
                    is_dark: true,
                };
                let view = View::new(&scene, &hull);
                for &p in &hull {
                    let [x, y] = project(view.rotation.apply(p) * view.scale);
                    assert!(x.abs() < 0.485 && y.abs() < 0.485, "{style:?} step {step}");
                }
                assert!(view.shadow[0] + view.shadow[2] < 1.0);
            }
        }
    }
}
