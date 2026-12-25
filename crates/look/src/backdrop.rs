//! How a spectrum is laid out behind a whole window: soft shapes for the blur to spread.

use std::f32::consts::PI;

use app_core::settings::{SpectrumColor, SpectrumStyle};

use crate::color::{Hsla, rgb};
use crate::spectrum_paint::hue;

/// Below this a bar is not painted (a settled or paused spectrum is invisible).
pub const MIN_LEVEL: f32 = 0.02;

/// How far up the window a full-scale bar reaches.
const RISE_REACH: f32 = 0.58;

const MIRROR_REACH: f32 = 0.5;

const SLOT_PX: f32 = 56.;

/// Blur-relative spacing factor: a Gaussian with sigma = `blur` merges bars
/// closer than ~1.45*sigma anyway, so spacing bars out with blur cuts GPU
/// shadow overdraw dramatically with no visible loss of detail.
const BLUR_SLOT_FACTOR: f32 = 1.45;

const MIN_BARS: usize = 8;

const MAX_BARS: usize = 28;

const RADIAL_MIN_BARS: usize = 8;

const RADIAL_MAX_BARS: usize = 14;

/// How the bars of a style are laid out behind the window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    /// Bars rising from the bottom edge.
    Rise,
    /// Bars mirrored around a line a little under the middle (SoundCloud).
    Mirror,
    /// Glows on a ring around the centre, mirrored left and right (Gutter).
    Radial,
}

pub fn shape(style: SpectrumStyle) -> Shape {
    match style {
        SpectrumStyle::SoundCloud => Shape::Mirror,
        SpectrumStyle::Gutter => Shape::Radial,
        SpectrumStyle::Cover
        | SpectrumStyle::Silhouette
        | SpectrumStyle::Zones
        | SpectrumStyle::Analyzer
        | SpectrumStyle::Monstercat
        | SpectrumStyle::Braindance
        | SpectrumStyle::Wavetrain3D
        | SpectrumStyle::WavetrainRibbon3D
        | SpectrumStyle::WavetrainMesh3D => Shape::Rise,
    }
}

/// Adaptive bar count: keeps crisp spacing at low blur and widens the pitch
/// with blur sigma (Nyquist limit) so large blurs do not stack dozens of
/// redundant drop-shadow quads over the same pixels.
pub fn bar_count(shape: Shape, width: f32, blur: f32) -> usize {
    match shape {
        Shape::Radial => {
            let t = ((blur - 24.) / 72.).clamp(0., 1.);
            (RADIAL_MAX_BARS as f32 - t * (RADIAL_MAX_BARS - RADIAL_MIN_BARS) as f32).round()
                as usize
        }
        Shape::Rise | Shape::Mirror => {
            let slot = SLOT_PX.max(blur * BLUR_SLOT_FACTOR);
            ((width / slot).round() as usize).clamp(MIN_BARS, MAX_BARS)
        }
    }
}

/// Whether `next` differs visibly enough from `prev` to justify a redraw.
/// Two all-silent frames (`< min_level`) never differ visibly.
pub fn bars_visibly_changed(prev: &[f32], next: &[f32], min_level: f32, epsilon: f32) -> bool {
    let prev_any = prev.iter().any(|&v| v >= min_level);
    let next_any = next.iter().any(|&v| v >= min_level);
    if !prev_any && !next_any {
        return false;
    }
    if prev_any != next_any || prev.len() != next.len() {
        return true;
    }
    prev.iter()
        .zip(next)
        .any(|(&a, &b)| (a - b).abs() >= epsilon)
}

/// One soft shape: a rounded box (`x`, `y`, `w`, `h` in px from the window's
/// top left) that the blur spreads out, its place in the spectrum `t`
/// (0 = lows) for rainbow colouring, and its strength 0..=1.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Glow {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub t: f32,
    pub level: f32,
}

/// Lay `bars` (0..=1) out as glows over a `width` × `height` window into `out`
/// (reusing its allocation). `reach` is the blur, which the rising bars extend
/// past the bottom edge by, so their feet stay solid instead of fading at the
/// window edge.
pub fn glows_into(
    shape: Shape,
    bars: &[f32],
    width: f32,
    height: f32,
    reach: f32,
    out: &mut Vec<Glow>,
) {
    out.clear();
    let count = bars.len();
    if count == 0 || width < 1. || height < 1. {
        return;
    }
    let inv_last = if count > 1 {
        1. / (count - 1) as f32
    } else {
        0.
    };
    match shape {
        Shape::Rise | Shape::Mirror => {
            let slot = width / count as f32;
            let w = slot * 0.86;
            let inset = (slot - w) / 2.;
            let cy = height * 0.56;
            for (i, &v) in bars.iter().enumerate() {
                if v < MIN_LEVEL {
                    continue;
                }
                let x = i as f32 * slot + inset;
                let lift = v.powf(1.2);
                let (y, h) = if shape == Shape::Rise {
                    let h = lift * height * RISE_REACH;
                    (height - h, h + reach)
                } else {
                    let h = lift * height * MIRROR_REACH;
                    (cy - h / 2., h)
                };
                out.push(Glow {
                    x,
                    y,
                    w,
                    h,
                    t: i as f32 * inv_last,
                    level: v,
                });
            }
        }
        Shape::Radial => {
            let side = width.min(height);
            let (cx, cy) = (width / 2., height / 2.);
            let ring = side * 0.2;
            let density_boost = (RADIAL_MAX_BARS as f32 / count as f32).sqrt();
            let bass = bars[..count.div_ceil(6)].iter().copied().fold(0., f32::max);
            if bass >= MIN_LEVEL {
                let d = ring * (1.4 + 0.3 * bass);
                out.push(Glow {
                    x: cx - d / 2.,
                    y: cy - d / 2.,
                    w: d,
                    h: d,
                    t: 0.,
                    level: bass * 0.7,
                });
            }
            for (i, &v) in bars.iter().enumerate() {
                if v < MIN_LEVEL {
                    continue;
                }
                // bass at the top, highs at the bottom, both sides
                let angle = PI * (i as f32 + 0.5) / count as f32;
                let r = ring + v * side * 0.26;
                let d = side * (0.045 + 0.07 * v) * density_boost;
                let (sin_a, cos_a) = angle.sin_cos();
                let dy = cy - r * cos_a;
                let t = i as f32 * inv_last;
                for sign in [-1., 1.] {
                    let gx = cx + sign * r * sin_a;
                    out.push(Glow {
                        x: gx - d / 2.,
                        y: dy - d / 2.,
                        w: d,
                        h: d,
                        t,
                        level: v,
                    });
                }
            }
        }
    }
}

/// Smallest per-bar change worth triggering a window redraw for (~1/400th scale).
pub const BAR_EPSILON: f32 = 0.0025;

pub fn glow_color(
    style: SpectrumStyle,
    color: SpectrumColor,
    accent: Hsla,
    signal: Hsla,
    glow: Glow,
) -> Hsla {
    match color {
        SpectrumColor::Rainbow => hue(glow.t, 1.),
        SpectrumColor::Theme if style == SpectrumStyle::SoundCloud => rgb(0xff7a1a),
        // Braindance: the highs in the HUD's signal colour
        _ if style == SpectrumStyle::Braindance && glow.t > 0.5 => signal,
        _ => accent,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glows(shape: Shape, bars: &[f32], width: f32, height: f32, reach: f32) -> Vec<Glow> {
        let mut out = Vec::new();
        glows_into(shape, bars, width, height, reach, &mut out);
        out
    }

    #[test]
    fn every_style_has_a_backdrop_shape() {
        assert_eq!(shape(SpectrumStyle::SoundCloud), Shape::Mirror);
        assert_eq!(shape(SpectrumStyle::Gutter), Shape::Radial);
        assert_eq!(shape(SpectrumStyle::Monstercat), Shape::Rise);
        assert_eq!(shape(SpectrumStyle::Silhouette), Shape::Rise);
    }

    #[test]
    fn bar_count_follows_width_and_thins_out_at_high_blur() {
        assert_eq!(bar_count(Shape::Rise, 100., 36.), MIN_BARS);
        assert_eq!(bar_count(Shape::Rise, 1_120., 36.), 20);
        assert_eq!(bar_count(Shape::Mirror, 10_000., 36.), MAX_BARS);
        // At maximum blur, Nyquist spacing thins bars to avoid heavy overdraw.
        assert!(bar_count(Shape::Rise, 1_400., 96.) < bar_count(Shape::Rise, 1_400., 36.));
        assert_eq!(bar_count(Shape::Radial, 400., 24.), RADIAL_MAX_BARS);
        assert_eq!(bar_count(Shape::Radial, 400., 96.), RADIAL_MIN_BARS);
    }

    #[test]
    fn silent_and_tiny_changes_skip_redraws() {
        let quiet_a = vec![0.0, 0.01, 0.015];
        let quiet_b = vec![0.019, 0.0, 0.005];
        assert!(!bars_visibly_changed(
            &quiet_a,
            &quiet_b,
            MIN_LEVEL,
            BAR_EPSILON
        ));

        let live_a = vec![0.4, 0.5, 0.2];
        let live_near = vec![0.401, 0.501, 0.201];
        assert!(!bars_visibly_changed(
            &live_a,
            &live_near,
            MIN_LEVEL,
            BAR_EPSILON
        ));

        let live_moved = vec![0.4, 0.52, 0.2];
        assert!(bars_visibly_changed(
            &live_a,
            &live_moved,
            MIN_LEVEL,
            BAR_EPSILON
        ));

        // Transitioning between silent and visible always triggers a redraw.
        assert!(bars_visibly_changed(
            &quiet_a,
            &live_a,
            MIN_LEVEL,
            BAR_EPSILON
        ));
        assert!(bars_visibly_changed(
            &live_a,
            &quiet_a,
            MIN_LEVEL,
            BAR_EPSILON
        ));
    }

    #[test]
    fn silent_bars_paint_nothing() {
        let bars = vec![0.; 20];
        for shape in [Shape::Rise, Shape::Mirror, Shape::Radial] {
            assert!(glows(shape, &bars, 1_200., 800., 30.).is_empty());
        }
    }

    #[test]
    fn rising_bars_stand_on_the_bottom_edge_and_reach_past_it() {
        let bars = [1., 0.5, 0.];
        let out = glows(Shape::Rise, &bars, 300., 1_000., 40.);
        assert_eq!(out.len(), 2, "the silent bar is skipped");
        for glow in &out {
            assert!((glow.y + glow.h - (1_000. + 40.)).abs() < 1e-3);
            assert!(glow.x >= 0. && glow.x + glow.w <= 300.);
        }
        assert!(out[0].h > out[1].h, "louder is taller");
        assert!((out[0].y - (1_000. - 1_000. * RISE_REACH)).abs() < 1e-3);
    }

    #[test]
    fn mirrored_bars_are_centred_on_one_line() {
        let out = glows(Shape::Mirror, &[0.3, 0.9], 200., 600., 20.);
        let centre = |g: &Glow| g.y + g.h / 2.;
        assert!((centre(&out[0]) - centre(&out[1])).abs() < 1e-3);
    }

    #[test]
    fn radial_glows_mirror_left_and_right() {
        let mut bars = vec![0.; RADIAL_MAX_BARS];
        bars[4] = 0.8;
        let out = glows(Shape::Radial, &bars, 800., 600., 20.);
        assert_eq!(out.len(), 2, "one bar, both sides, no bass disc");
        let mid = |g: &Glow| g.x + g.w / 2.;
        assert!((mid(&out[0]) + mid(&out[1]) - 800.).abs() < 1e-3);
        assert!((out[0].y - out[1].y).abs() < 1e-3);
    }
}
