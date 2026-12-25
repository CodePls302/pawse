//! `look`'s playlist waveform in the theme's colours, on the row of the playlist that plays
//! (`PlaylistsView`), between its name and its track count.

use gpui::{App, Bounds, Hsla, Pixels, Window};
pub use look::playlist_waveform::{
    PlaylistWaveformState, WAVEFORM_HEIGHT, WAVEFORM_MIN_WIDTH, WAVEFORM_WIDTH,
    resolve_playlist_waveform_state,
};
use spectrum::Analyzer;
use ui_components::cyber;

use super::paint::{Shapes, bounds as our_bounds};
use crate::cover_skin::color::ours;
use crate::theme_colors::Colors;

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

fn colors(playing: bool, cx: &App) -> (look::color::Hsla, look::color::Hsla) {
    let (left, right) = waveform_colors(playing, cx);
    (ours(left), ours(right))
}

/// Paints the live moving waveform into `bounds` using the live `Analyzer`.
pub fn paint_live(
    analyzer: &Analyzer,
    phase: f32,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &App,
) {
    look::playlist_waveform::paint_live(
        analyzer,
        phase,
        our_bounds(bounds),
        colors(true, cx),
        &mut Shapes(window),
    );
}

/// Paints the calm, settled waveform into `bounds` (used when paused or when
/// reduce-motion / casting disables the live feed).
pub fn paint_settled(
    playing_indicator: bool,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &App,
) {
    look::playlist_waveform::paint_settled(
        playing_indicator,
        our_bounds(bounds),
        colors(playing_indicator, cx),
        &mut Shapes(window),
    );
}
