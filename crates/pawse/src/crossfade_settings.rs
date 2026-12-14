//! The Crossfade group in Settings → General: the length slider (0 is off)
//! and "Keep albums gapless".

use gpui::{App, AppContext, Entity, Global, ParentElement, SharedString, Styled};
use gpui::{Subscription, div, px};
use gpui_component::slider::{Slider, SliderEvent, SliderState};
use gpui_component::{Disableable, h_flex, switch::Switch};
use ui_components::settings::{SettingField, SettingGroup, SettingItem};
use ui_resources::i18n::crossfade_strings;

use crate::localization::tr;
use crate::settings_store::{
    CROSSFADE_MAX_SECS, CROSSFADE_STEP_SECS, CrossfadeSettings, SettingsStore, notify_save_error,
};
use crate::theme_colors::Colors;

const SLIDER_WIDTH: f32 = 160.;
const LABEL_MIN_WIDTH: f32 = 48.;

/// The slider outlives the pages, which are rebuilt on every settings change
/// (`pawse/src/doc.md`, "Main view"); made on first use.
struct LengthSlider {
    slider: Entity<SliderState>,
    _changes: Subscription,
}

impl Global for LengthSlider {}

fn length_slider(cx: &mut App) -> Entity<SliderState> {
    if let Some(existing) = cx.try_global::<LengthSlider>() {
        return existing.slider.clone();
    }
    let secs = cx.global::<SettingsStore>().crossfade().secs;
    let slider = cx.new(|_| {
        SliderState::new()
            .min(0.)
            .max(CROSSFADE_MAX_SECS)
            .step(CROSSFADE_STEP_SECS)
            .default_value(secs)
    });
    let changes = cx.subscribe(&slider, |_, event: &SliderEvent, cx| {
        let SliderEvent::Change(value) = event else {
            return;
        };
        let secs = value.start();
        if secs != cx.global::<SettingsStore>().crossfade().secs {
            update(cx, |s| s.secs = secs);
        }
    });
    cx.set_global(LengthSlider {
        slider: slider.clone(),
        _changes: changes,
    });
    slider
}

fn update(cx: &mut App, change: impl FnOnce(&mut CrossfadeSettings)) {
    let mut settings = cx.global::<SettingsStore>().crossfade();
    change(&mut settings);
    if let Err(e) = cx.global_mut::<SettingsStore>().set_crossfade(settings) {
        notify_save_error(cx, e);
    }
    crate::crossfade::refresh(cx);
}

fn length_label(secs: f32) -> SharedString {
    let strings = crossfade_strings();
    if secs <= 0. {
        return strings.off.clone();
    }
    let number = if secs.fract() == 0. {
        format!("{secs:.0}")
    } else {
        format!("{secs:.1}").replace('.', &tr().decimal_separator)
    };
    format!("{number} {}", strings.seconds_unit).into()
}

pub fn settings_group() -> SettingGroup {
    let strings = crossfade_strings();
    SettingGroup::new()
        .title(strings.title.clone())
        .description(strings.about.clone())
        .item(
            SettingItem::new(
                strings.length.clone(),
                SettingField::render(|_window, cx: &mut App| {
                    let slider = length_slider(cx);
                    let secs = cx.global::<SettingsStore>().crossfade().secs;
                    h_flex()
                        .gap_3()
                        .items_center()
                        .justify_end()
                        .child(
                            div()
                                .min_w(px(LABEL_MIN_WIDTH))
                                .text_right()
                                .text_sm()
                                .text_color(Colors::muted_foreground(cx))
                                .child(length_label(secs)),
                        )
                        .child(div().w(px(SLIDER_WIDTH)).child(Slider::new(&slider)))
                }),
            )
            .description(strings.length_desc.clone()),
        )
        .item(
            SettingItem::new(
                strings.keep_albums.clone(),
                SettingField::render(|_window, cx: &mut App| {
                    let settings = cx.global::<SettingsStore>().crossfade();
                    h_flex().items_center().justify_end().child(
                        Switch::new("crossfade-keep-albums")
                            .checked(settings.keep_albums_gapless)
                            .disabled(settings.secs <= 0.)
                            .on_click(|on, _, cx| update(cx, |s| s.keep_albums_gapless = *on)),
                    )
                }),
            )
            .description(strings.keep_albums_desc.clone()),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_label_reads_off_whole_and_half_seconds() {
        // The active language is process-wide; tests run in English.
        assert_eq!(length_label(0.), "Off");
        assert_eq!(length_label(6.), "6 s");
        assert_eq!(length_label(6.5), "6.5 s");
    }
}
