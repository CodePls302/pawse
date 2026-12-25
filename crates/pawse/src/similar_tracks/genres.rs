use gpui::{
    AnyView, App, ParentElement, SharedString, Styled, Window, div, prelude::FluentBuilder,
};
use gpui_component::{tooltip::Tooltip, v_flex};
use music_library::SoundGenres;
pub use similar_tracks::genres::albums;

use crate::settings_store::SettingsStore;
use crate::theme_colors::Colors;

const DIMMED: f32 = 0.6;

pub fn shown(cx: &App) -> bool {
    let settings = cx.global::<SettingsStore>();
    settings.similar_tracks_enabled() && settings.sound_genres_shown() && !super::gpu_missing(cx)
}

pub fn filter(cx: &App) -> Option<SoundGenres<'static>> {
    shown(cx).then(similar_tracks::genres::filter)
}

pub fn dimmed(cx: &App) -> gpui::Hsla {
    Colors::muted_foreground(cx).opacity(DIMMED)
}

pub fn tooltip(
    tags: SharedString,
    heard: SharedString,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    Tooltip::element(move |_, cx| {
        v_flex()
            .gap_0p5()
            .when(!tags.is_empty(), |list| list.child(tags.clone()))
            .when(!heard.is_empty(), |list| {
                list.child(div().text_color(dimmed(cx)).child(heard.clone()))
            })
    })
    .build(window, cx)
}
