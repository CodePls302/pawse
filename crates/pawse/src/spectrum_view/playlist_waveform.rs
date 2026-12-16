//! Live animated moving waveform displayed on the currently playing playlist
//! row in `PlaylistsView`, positioned directly between the playlist name and
//! the track count.
//!
//! Driven by the live audio spectrum feed while playing (with subtle travelling
//! motion so quiet passages remain visibly alive) and settles cleanly to a calm
//! static indicator when paused.

use std::f32::consts::TAU;

use gpui::{
    App, Bounds, Hsla, Path, Pixels, Point, Window, fill, linear_color_stop, linear_gradient,
    point, px, size,
};
use spectrum::Analyzer;
use ui_components::cyber;

use crate::playback_queue::QueueSource;
use crate::spectrum_view::paint;
use crate::theme_colors::Colors;

/// Default width of the inline playlist waveform widget (px).
pub const WAVEFORM_WIDTH: f32 = 96.;
/// Default height of the inline playlist waveform widget (px).
pub const WAVEFORM_HEIGHT: f32 = 24.;
/// Minimum width below which the overlay skips painting the waveform.
pub const WAVEFORM_MIN_WIDTH: f32 = 40.;

const SAMPLES: usize = 36;
const BAND_RANGE_DB: (f32, f32) = (-16., -74.);
const SOLID: (Point<f32>, Point<f32>, Point<f32>) = (point(0., 1.), point(0., 1.), point(0., 1.));

/// Display state of a playlist row's inline waveform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaylistWaveformState {
    /// This playlist is the active queue source and audio is actively playing.
    Playing,
    /// This playlist is the active queue source, currently paused.
    Paused,
}

/// Pure rule determining whether a given playlist row should display a waveform
/// and whether it should animate or rest calmly.
pub fn resolve_playlist_waveform_state(
    playlist_id: i64,
    source: QueueSource,
    has_current_track: bool,
    is_playing: bool,
) -> Option<PlaylistWaveformState> {
    if !has_current_track {
        return None;
    }
    match source {
        QueueSource::Playlist(id) if id == playlist_id => Some(if is_playing {
            PlaylistWaveformState::Playing
        } else {
            PlaylistWaveformState::Paused
        }),
        _ => None,
    }
}

/// Computes `count` normalized mirrored waveform amplitudes (`0.0..=1.0`) from
/// the current live spectrum `freqs`/`levels` and a continuous `phase` (radians)
/// so the waveform smoothly travels horizontally while tracking real audio energy.
pub fn sample_live_waveform(
    freqs: &[f32],
    levels: &[f32],
    phase: f32,
    count: usize,
    out: &mut Vec<f32>,
) {
    out.clear();
    if count == 0 {
        return;
    }
    let mut bands = Vec::new();
    paint::fold_bars_into(freqs, levels, BAND_RANGE_DB, 16, &mut bands);
    let energy: f32 = if bands.is_empty() {
        0.0
    } else {
        bands.iter().copied().sum::<f32>() / bands.len() as f32
    };
    let bass: f32 = bands.iter().take(4).copied().fold(0.0_f32, f32::max);
    let mid: f32 = bands
        .iter()
        .skip(4)
        .take(6)
        .copied()
        .fold(0.0_f32, f32::max);
    let high: f32 = bands.iter().skip(10).copied().fold(0.0_f32, f32::max);

    let last = count.saturating_sub(1).max(1) as f32;
    out.reserve(count);
    for i in 0..count {
        let u = i as f32 / last;
        // Taper cleanly to zero at left and right edges so the wave never clips.
        let window = (u * std::f32::consts::PI).sin().max(0.0).powf(0.85);

        // Travelling multi-harmonic carrier modulated by live spectrum bands.
        let band_pos = ((u * 0.85 + (phase / TAU).fract() * 0.35).fract())
            * (bands.len().saturating_sub(1) as f32);
        let band_val = if bands.len() >= 2 {
            let lo = (band_pos.floor() as usize).min(bands.len() - 2);
            let frac = band_pos - lo as f32;
            bands[lo] * (1.0 - frac) + bands[lo + 1] * frac
        } else {
            energy
        };

        let w1 = (u * TAU * 2.0 - phase * 1.45).sin().abs();
        let w2 = (u * TAU * 4.5 + phase * 2.15).sin().abs();
        let w3 = (u * TAU * 7.0 - phase * 3.10).cos().abs();

        // Keep subtle breathing motion even during quiet intros while letting
        // real bass/mid/band energy dominate.
        let live_drive = 0.45 * band_val + 0.30 * bass * w1 + 0.17 * mid * w2 + 0.08 * high * w3;
        let idle_motion = 0.14 + 0.10 * w1 + 0.05 * w2;
        let amp = (idle_motion * (1.0 - energy * 0.55) + live_drive * 1.15).clamp(0.05, 1.0);
        out.push((amp * window).clamp(0.0, 1.0));
    }
}

/// Computes calm resting amplitudes for the paused / reduced-motion state.
pub fn sample_settled_waveform(count: usize, out: &mut Vec<f32>) {
    out.clear();
    if count == 0 {
        return;
    }
    let last = count.saturating_sub(1).max(1) as f32;
    out.reserve(count);
    for i in 0..count {
        let u = i as f32 / last;
        let window = (u * std::f32::consts::PI).sin();
        let ripple = 0.16 + 0.06 * (u * TAU * 2.0).sin().abs();
        out.push((ripple * window).clamp(0.0, 1.0));
    }
}

fn waveform_colors(playing: bool, cx: &App) -> (Hsla, Hsla) {
    if let Some(c) = cyber::chrome(cx) {
        if playing {
            (c.primary, c.signal)
        } else {
            (c.muted_fg.opacity(0.65), c.border.opacity(0.6))
        }
    } else {
        let primary = Colors::primary(cx);
        let muted = Colors::muted_foreground(cx);
        if playing {
            (primary, primary.opacity(0.75))
        } else {
            (muted.opacity(0.55), muted.opacity(0.4))
        }
    }
}

/// Paints the live moving waveform into `bounds` using the live `Analyzer`.
pub fn paint_live(
    analyzer: &Analyzer,
    phase: f32,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &App,
) {
    let mut amps = Vec::with_capacity(SAMPLES);
    sample_live_waveform(
        analyzer.frequencies(),
        analyzer.levels(),
        phase,
        SAMPLES,
        &mut amps,
    );
    let (left_color, right_color) = waveform_colors(true, cx);
    paint_ribbon(&amps, left_color, right_color, true, bounds, window);
}

/// Paints the calm, settled waveform into `bounds` (used when paused or when
/// reduce-motion / casting disables the live feed).
pub fn paint_settled(
    playing_indicator: bool,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &App,
) {
    let mut amps = Vec::with_capacity(SAMPLES);
    sample_settled_waveform(SAMPLES, &mut amps);
    let (left_color, right_color) = waveform_colors(playing_indicator, cx);
    paint_ribbon(
        &amps,
        left_color,
        right_color,
        playing_indicator,
        bounds,
        window,
    );
}

fn paint_ribbon(
    amps: &[f32],
    left_color: Hsla,
    right_color: Hsla,
    active: bool,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    if w < 8. || h < 6. || amps.len() < 2 {
        return;
    }
    let origin = bounds.origin;
    let mid_y = h * 0.5;
    let max_half = (h * 0.44).max(2.);

    // Subtle horizontal baseline
    window.paint_quad(fill(
        Bounds::new(
            point(origin.x, origin.y + px(mid_y - 0.5)),
            size(px(w), px(1.)),
        ),
        left_color.opacity(if active { 0.18 } else { 0.14 }),
    ));

    let n = amps.len();
    let dx = w / (n - 1) as f32;
    let at = |x: f32, y: f32| point(origin.x + px(x), origin.y + px(y));

    // Filled mirrored waveform ribbon
    let mut ribbon = Path::new(at(0., mid_y));
    ribbon.vertices.reserve((n - 1) * 6);
    for i in 0..(n - 1) {
        let x0 = i as f32 * dx;
        let x1 = (i + 1) as f32 * dx;
        let a0 = amps[i] * max_half;
        let a1 = amps[i + 1] * max_half;
        let top0 = at(x0, mid_y - a0);
        let top1 = at(x1, mid_y - a1);
        let bot0 = at(x0, mid_y + a0);
        let bot1 = at(x1, mid_y + a1);
        ribbon.push_triangle((top0, top1, bot1), SOLID);
        ribbon.push_triangle((top0, bot1, bot0), SOLID);
    }
    let fill_alpha = if active { 0.34 } else { 0.16 };
    window.paint_path(
        ribbon,
        linear_gradient(
            90.,
            linear_color_stop(left_color.opacity(fill_alpha), 0.),
            linear_color_stop(right_color.opacity(fill_alpha), 1.),
        ),
    );

    // Crisp upper and lower waveform crests
    let stroke_half = if active { 0.85 } else { 0.6 };
    let stroke_alpha = if active { 0.92 } else { 0.55 };
    for sign in [-1.0_f32, 1.0_f32] {
        let mut crest = Path::new(at(0., mid_y));
        crest.vertices.reserve((n - 1) * 6);
        for i in 0..(n - 1) {
            let x0 = i as f32 * dx;
            let x1 = (i + 1) as f32 * dx;
            let y0 = mid_y + sign * amps[i] * max_half;
            let y1 = mid_y + sign * amps[i + 1] * max_half;
            let a = at(x0, y0 - stroke_half);
            let b = at(x1, y1 - stroke_half);
            let c = at(x1, y1 + stroke_half);
            let d = at(x0, y0 + stroke_half);
            crest.push_triangle((a, b, c), SOLID);
            crest.push_triangle((a, c, d), SOLID);
        }
        window.paint_path(
            crest,
            linear_gradient(
                90.,
                linear_color_stop(left_color.opacity(stroke_alpha), 0.),
                linear_color_stop(right_color.opacity(stroke_alpha), 1.),
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_playing_paused_and_none_cleanly() {
        assert_eq!(
            resolve_playlist_waveform_state(42, QueueSource::Playlist(42), true, true),
            Some(PlaylistWaveformState::Playing)
        );
        assert_eq!(
            resolve_playlist_waveform_state(42, QueueSource::Playlist(42), true, false),
            Some(PlaylistWaveformState::Paused)
        );
        assert_eq!(
            resolve_playlist_waveform_state(42, QueueSource::Playlist(99), true, true),
            None
        );
        assert_eq!(
            resolve_playlist_waveform_state(42, QueueSource::Playlist(42), false, true),
            None
        );
        assert_eq!(
            resolve_playlist_waveform_state(42, QueueSource::AllTracks, true, true),
            None
        );
        assert_eq!(
            resolve_playlist_waveform_state(42, QueueSource::Unknown, true, true),
            None
        );
    }

    #[test]
    fn live_waveform_tapers_edges_responds_to_energy_and_animates_with_phase() {
        let freqs: Vec<f32> = (0..64)
            .map(|i| spectrum::frequency(i as f32 / 63.))
            .collect();
        let quiet = vec![-90.0_f32; 64];
        let loud = vec![-20.0_f32; 64];

        let mut w_quiet = Vec::new();
        let mut w_loud_a = Vec::new();
        let mut w_loud_b = Vec::new();

        sample_live_waveform(&freqs, &quiet, 0.0, SAMPLES, &mut w_quiet);
        sample_live_waveform(&freqs, &loud, 0.0, SAMPLES, &mut w_loud_a);
        sample_live_waveform(&freqs, &loud, 1.3, SAMPLES, &mut w_loud_b);

        assert_eq!(w_quiet.len(), SAMPLES);
        assert_eq!(w_loud_a.len(), SAMPLES);
        assert!(w_loud_a[0] < 0.01 && w_loud_a[SAMPLES - 1] < 0.01);
        let loud_peak = w_loud_a.iter().copied().fold(0.0_f32, f32::max);
        let quiet_peak = w_quiet.iter().copied().fold(0.0_f32, f32::max);
        assert!(
            loud_peak > quiet_peak * 1.8,
            "loud peak {loud_peak} should clearly exceed quiet peak {quiet_peak}"
        );
        assert!(
            w_loud_a
                .iter()
                .zip(&w_loud_b)
                .any(|(a, b)| (a - b).abs() > 0.03),
            "waveform should animate smoothly as phase advances"
        );
    }

    #[test]
    fn settled_waveform_stays_calm_and_bounded() {
        let mut settled = Vec::new();
        sample_settled_waveform(SAMPLES, &mut settled);
        assert_eq!(settled.len(), SAMPLES);
        assert!(settled[0] < 0.01 && settled[SAMPLES - 1] < 0.01);
        assert!(settled.iter().all(|&v| (0.0..=0.35).contains(&v)));
    }
}
