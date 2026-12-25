//! The cover as an object that turns: what `cover_art_3d` works out, in the form that
//! `ArtView.java` hands to OpenGL ES.

use app_core::settings::CoverArt3DStyle;
use cover_art_3d::beat::BeatEnvelope;
use cover_art_3d::layout::{GLOBAL_FLOATS, global_floats, indices, vertex_floats};
use cover_art_3d::physics::Art3DPhysics;
use cover_art_3d::scene::{RenderScene, View};
use cover_art_3d::{CoverTexture, Mesh, model};
use look::color::{Hsla, Rgba};
use spectrum::Analyzer;

/// Vertex and fragment shader of the object, then those of what is around it.
pub const SHADERS: [&str; 4] = [
    include_str!(concat!(env!("OUT_DIR"), "/vs_mesh.glsl")),
    include_str!(concat!(env!("OUT_DIR"), "/fs_mesh.glsl")),
    include_str!(concat!(env!("OUT_DIR"), "/vs_fullscreen.glsl")),
    include_str!(concat!(env!("OUT_DIR"), "/fs_composite.glsl")),
];

/// It goes on moving by itself.
pub const MOVING: i32 = 1;
/// It looks different from the last time.
pub const CHANGED: i32 = 2;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Touch {
    Begin,
    /// By density-independent pixels, in seconds.
    Drag(f32, f32, f32),
    End,
    Reset,
    Spin,
}

/// What the frame depends on besides the object itself.
#[derive(Clone, Copy)]
pub struct Surroundings<'a> {
    pub analyzer: &'a Analyzer,
    pub accent: Hsla,
    pub is_dark: bool,
    pub still: bool,
}

pub struct Art {
    style: CoverArt3DStyle,
    physics: Art3DPhysics,
    beat: BeatEnvelope,
    /// Without the vertices, which are only needed once.
    shape: Mesh,
    globals: [f32; GLOBAL_FLOATS],
}

impl Art {
    pub fn new(style: CoverArt3DStyle) -> Self {
        Self {
            style,
            physics: Art3DPhysics::new(style),
            beat: BeatEnvelope::new(),
            shape: outline(model(style)),
            globals: [0.; GLOBAL_FLOATS],
        }
    }

    pub fn touch(&mut self, touch: Touch) {
        match touch {
            Touch::Begin => self.physics.begin_drag(),
            Touch::Drag(x, y, seconds) => self.physics.drag_delta(x, y, seconds),
            Touch::End => self.physics.end_drag(),
            Touch::Reset => self.physics.trigger_reset(self.style),
            Touch::Spin => self.physics.flick_spin(9.5),
        }
    }

    /// The uniforms for a picture of `size` pixels, and [`MOVING`] and [`CHANGED`].
    pub fn frame(
        &mut self,
        style: CoverArt3DStyle,
        around: Surroundings<'_>,
        seconds: f32,
        playing: bool,
        size: u32,
    ) -> (&[f32], i32) {
        if style != self.style {
            self.style = style;
            self.shape = outline(model(style));
            self.physics.trigger_reset(style);
        }
        let Surroundings {
            analyzer, still, ..
        } = around;
        self.beat
            .update(analyzer.frequencies(), analyzer.levels(), seconds, playing);
        let pulse = self.beat.pulse();
        self.physics.step(seconds, style, playing, still, pulse);
        let (yaw, pitch, roll) = self.physics.effective_pose(style, playing, still, pulse);
        let accent = Rgba::from(around.accent);
        let scene = RenderScene {
            style,
            yaw,
            pitch,
            roll,
            spin_angle: self.physics.spin_angle,
            zoom: self.physics.zoom,
            beat_pulse: if still { 0. } else { pulse },
            bass_level: if still { 0. } else { self.beat.bass_level() },
            accent: [accent.r, accent.g, accent.b],
            is_dark: around.is_dark,
        };
        let view = View::new(&scene, &self.shape.hull);
        let globals = global_floats(&scene, &view, (size, 1));
        let changed = globals != self.globals;
        self.globals = globals;
        let moving = self.physics.is_moving() || (!still && (playing || self.beat.is_active()));
        let flags = if moving { MOVING } else { 0 } | if changed { CHANGED } else { 0 };
        (&self.globals, flags)
    }
}

fn outline(mesh: Mesh) -> Mesh {
    Mesh {
        vertices: Vec::new(),
        opaque: Vec::new(),
        glass: Vec::new(),
        ..mesh
    }
}

/// How many indices are of opaque triangles, how many there are, the indices, the vertices.
pub fn model_bytes(style: CoverArt3DStyle) -> Vec<u8> {
    let mesh = model(style);
    let indices = indices(&mesh);
    let counts = [mesh.opaque.len() as u32, indices.len() as u32];
    let whole = counts.into_iter().chain(indices).flat_map(u32::to_le_bytes);
    let vertices = vertex_floats(&mesh);
    whole
        .chain(vertices.into_iter().flat_map(f32::to_le_bytes))
        .collect()
}

/// The side of the square texture, then every mip level as RGBA. Without a picture that is a
/// drawn one in the colours of the theme.
pub fn cover_bytes(argb: &[i32], width: u32, accent: Hsla, is_dark: bool) -> Vec<u8> {
    let bgra: Vec<u8> = argb.iter().flat_map(|pixel| pixel.to_le_bytes()).collect();
    let height = (argb.len() as u32).checked_div(width).unwrap_or(0);
    let cover = CoverTexture::from_bgra(&bgra, width, height).unwrap_or_else(|| {
        let accent = Rgba::from(accent);
        CoverTexture::fallback([accent.r, accent.g, accent.b], is_dark)
    });
    let mut bytes = cover.size().to_le_bytes().to_vec();
    for level in cover.levels() {
        bytes.extend(&level.rgba);
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn around(analyzer: &Analyzer, still: bool) -> Surroundings<'_> {
        Surroundings {
            analyzer,
            accent: look::color::rgb(0x3366ff),
            is_dark: true,
            still,
        }
    }

    #[test]
    fn a_paused_object_comes_to_rest_and_a_touch_wakes_it() {
        let analyzer = Analyzer::new();
        let mut art = Art::new(CoverArt3DStyle::Vinyl);
        let frame = |art: &mut Art, playing, still| {
            let around = around(&analyzer, still);
            art.frame(CoverArt3DStyle::Vinyl, around, 0.016, playing, 512)
                .1
        };
        assert_eq!(frame(&mut art, true, false), MOVING | CHANGED);
        for _ in 0..500 {
            frame(&mut art, false, false);
        }
        assert_eq!(frame(&mut art, false, false), 0);
        art.touch(Touch::Spin);
        assert_eq!(frame(&mut art, false, false), MOVING | CHANGED);
        // Somebody who wants no animations gets a record that stands still.
        for _ in 0..500 {
            frame(&mut art, true, true);
        }
        assert_eq!(frame(&mut art, true, true), 0);
    }

    #[test]
    fn models_and_covers_arrive_whole() {
        for style in CoverArt3DStyle::ALL {
            let bytes = model_bytes(style);
            let word = |at: usize| {
                let four = bytes[at * 4..at * 4 + 4].try_into().expect("four bytes");
                u32::from_le_bytes(four) as usize
            };
            let (opaque, all) = (word(0), word(1));
            assert!(opaque > 0 && opaque <= all, "{style:?}");
            let vertices = (bytes.len() / 4 - 2 - all) / 13;
            assert_eq!(bytes.len(), (2 + all + vertices * 13) * 4, "{style:?}");
            assert!((2..2 + all).all(|at| word(at) < vertices), "{style:?}");
        }
        let accent = look::color::rgb(0x3366ff);
        let picture = vec![0xff10_2030_u32 as i32; 64 * 64];
        let bytes = cover_bytes(&picture, 64, accent, true);
        assert_eq!(bytes[..8], [64, 0, 0, 0, 0x10, 0x20, 0x30, 255]);
        assert_eq!(
            bytes.len(),
            4 + 4 * (0..7).map(|i| 1 << (2 * i)).sum::<usize>()
        );
        assert!(cover_bytes(&[], 0, accent, true).len() > 4);
    }

    #[test]
    fn shaders_are_for_opengl_es() {
        for shader in SHADERS {
            assert!(shader.starts_with("#version 300 es"), "{shader}");
        }
    }
}
