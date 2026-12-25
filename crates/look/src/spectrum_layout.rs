//! Where each spectrum style sits around the cover, and how fast it falls.

use app_core::settings::SpectrumStyle;
use spectrum::Settings;

use crate::spectrum_paint as paint;

/// The widest a spectrum under the cover gets.
pub const WIDE_MAX_WIDTH: f32 = 1_200.;
/// How much of the cover the one drawn on it takes.
pub const COVER_FRACTION: f32 = 0.3;
const MAX_POINTS: usize = 1_024;

/// The analyzer's point count for a plot of `width` px drawn in `style`.
pub fn points_for(style: SpectrumStyle, width: f32) -> Option<usize> {
    let width = paint::plot_width(style, width);
    (width > 1.)
        .then(|| ((width / paint::point_step(style, width)) as usize + 1).clamp(2, MAX_POINTS))
}

/// How the curve was made, in the small print of the measuring styles. `rate` 0 is unknown.
pub fn legend(settings: Settings, rate: u32) -> String {
    let fft = spectrum::window_len(if rate > 0 { rate } else { 44_100 });
    let fraction = (1. / settings.smoothing_octaves).round() as u32;
    let tilt = settings.tilt_db_per_octave;
    let tilt = if tilt > 0. {
        format!("tilt +{tilt} dB/oct")
    } else {
        "tilt off".to_string()
    };
    format!("FFT {fft} · 1/{fraction} oct · {tilt} · zones dBFS RMS")
}

pub struct Block {
    pub gap: f32,
    pub min: f32,
    pub share: f32,
    pub max: f32,
}

impl Block {
    pub fn fit(&self, stack: f32, keep: f32) -> Option<f32> {
        let height = (stack * self.share)
            .clamp(self.min, self.max)
            .min(stack - keep - self.gap);
        (height >= self.min).then_some(height)
    }
}

pub enum Placement {
    Overlay,
    Below(Block),
    Strip(Block),
}

pub fn placement(style: SpectrumStyle) -> Placement {
    match style {
        SpectrumStyle::Cover => Placement::Overlay,
        SpectrumStyle::Silhouette => Placement::Strip(Block {
            gap: 0.,
            min: 40.,
            share: 0.09,
            max: 112.,
        }),
        SpectrumStyle::Zones => Placement::Below(Block {
            gap: 22.,
            min: 110.,
            share: 0.22,
            max: 260.,
        }),
        SpectrumStyle::Analyzer => Placement::Below(Block {
            gap: 26.,
            min: 210.,
            share: 0.38,
            max: 420.,
        }),
        SpectrumStyle::Monstercat => Placement::Below(Block {
            gap: 22.,
            min: 110.,
            share: 0.26,
            max: 300.,
        }),
        SpectrumStyle::SoundCloud => Placement::Below(Block {
            gap: 20.,
            min: 90.,
            share: 0.2,
            max: 220.,
        }),
        SpectrumStyle::Gutter => Placement::Below(Block {
            gap: 16.,
            min: 200.,
            share: 0.42,
            max: 460.,
        }),
        SpectrumStyle::Braindance => Placement::Below(Block {
            gap: 16.,
            min: 76.,
            share: 0.22,
            max: 220.,
        }),
        SpectrumStyle::Wavetrain3D
        | SpectrumStyle::WavetrainRibbon3D
        | SpectrumStyle::WavetrainMesh3D => Placement::Below(Block {
            gap: 18.,
            min: 140.,
            share: 0.30,
            max: 340.,
        }),
    }
}

pub fn release_seconds(style: SpectrumStyle) -> f32 {
    match style {
        SpectrumStyle::Cover => 0.34,
        SpectrumStyle::Silhouette => 0.3,
        SpectrumStyle::Zones => 0.22,
        SpectrumStyle::Analyzer => 0.16,
        SpectrumStyle::Monstercat => 0.2,
        SpectrumStyle::SoundCloud => 0.18,
        SpectrumStyle::Gutter => 0.14,
        SpectrumStyle::Braindance => 0.18,
        SpectrumStyle::Wavetrain3D
        | SpectrumStyle::WavetrainRibbon3D
        | SpectrumStyle::WavetrainMesh3D => 0.22,
    }
}
