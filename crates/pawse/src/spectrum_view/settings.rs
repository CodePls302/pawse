use gpui::{
    App, AppContext, Axis, Context, Entity, ParentElement, SharedString, Styled, Subscription, div,
    px,
};
use gpui_component::{
    Selectable, Sizable,
    button::{Button, ButtonGroup},
    h_flex,
    slider::{Slider, SliderEvent, SliderState},
    switch::Switch,
};
use ui_components::cyber;
use ui_components::settings::{SettingField, SettingGroup, SettingItem};
use ui_resources::i18n::{spectrum_strings, track_spectrum_strings};

use crate::settings_store::{
    SPECTRUM_BACKDROP_BLUR_MAX, SPECTRUM_BACKDROP_BLUR_MIN, SPECTRUM_BACKDROP_OPACITY_MAX,
    SPECTRUM_BACKDROP_OPACITY_MIN, SettingsStore, SpectrumFrameRate, SpectrumSmoothing,
    SpectrumStyle, SpectrumTilt, notify_save_error,
};

pub(crate) const STYLES: [SpectrumStyle; 10] = [
    SpectrumStyle::Cover,
    SpectrumStyle::Silhouette,
    SpectrumStyle::Zones,
    SpectrumStyle::Analyzer,
    SpectrumStyle::Monstercat,
    SpectrumStyle::SoundCloud,
    SpectrumStyle::Gutter,
    SpectrumStyle::Wavetrain3D,
    SpectrumStyle::WavetrainRibbon3D,
    SpectrumStyle::WavetrainMesh3D,
];
pub(crate) const STYLES_CYBER: [SpectrumStyle; 11] = [
    SpectrumStyle::Cover,
    SpectrumStyle::Silhouette,
    SpectrumStyle::Zones,
    SpectrumStyle::Analyzer,
    SpectrumStyle::Monstercat,
    SpectrumStyle::SoundCloud,
    SpectrumStyle::Gutter,
    SpectrumStyle::Wavetrain3D,
    SpectrumStyle::WavetrainRibbon3D,
    SpectrumStyle::WavetrainMesh3D,
    SpectrumStyle::Braindance,
];

pub(crate) fn available_styles(cx: &App) -> &'static [SpectrumStyle] {
    if cyber::is_active(cx) {
        &STYLES_CYBER
    } else {
        &STYLES
    }
}
const TILTS: [SpectrumTilt; 3] = [
    SpectrumTilt::Off,
    SpectrumTilt::Gentle,
    SpectrumTilt::Standard,
];
const FRAME_RATES: [SpectrumFrameRate; 3] = [
    SpectrumFrameRate::HighRefresh,
    SpectrumFrameRate::Smooth,
    SpectrumFrameRate::Efficient,
];
pub(crate) const SMOOTHINGS: [SpectrumSmoothing; 4] = [
    SpectrumSmoothing::Auto,
    SpectrumSmoothing::Third,
    SpectrumSmoothing::Sixth,
    SpectrumSmoothing::Twelfth,
];

pub(crate) fn style_label(style: SpectrumStyle) -> SharedString {
    let s = spectrum_strings();
    match style {
        SpectrumStyle::Cover => s.style_cover.clone(),
        SpectrumStyle::Silhouette => s.style_silhouette.clone(),
        SpectrumStyle::Zones => s.style_zones.clone(),
        SpectrumStyle::Analyzer => s.style_analyzer.clone(),
        // brand-inspired looks: names are the same in every language
        SpectrumStyle::Monstercat => SharedString::new_static("Monstercat"),
        SpectrumStyle::SoundCloud => SharedString::new_static("SoundCloud"),
        SpectrumStyle::Gutter => SharedString::new_static("Dubstep Gutter"),
        SpectrumStyle::Braindance => SharedString::new_static("Braindance"),
        SpectrumStyle::Wavetrain3D => SharedString::new_static("3D Wavetrain"),
        SpectrumStyle::WavetrainRibbon3D => SharedString::new_static("3D Ribbon"),
        SpectrumStyle::WavetrainMesh3D => SharedString::new_static("3D Mesh"),
    }
}

fn tilt_label(tilt: SpectrumTilt) -> SharedString {
    match tilt {
        SpectrumTilt::Off => spectrum_strings().tilt_off.clone(),
        SpectrumTilt::Gentle => SharedString::new_static("3 dB"),
        SpectrumTilt::Standard => SharedString::new_static("4.5 dB"),
    }
}

pub(crate) fn smoothing_label(smoothing: SpectrumSmoothing) -> SharedString {
    match smoothing {
        SpectrumSmoothing::Auto => spectrum_strings().smoothing_auto.clone(),
        SpectrumSmoothing::Third => SharedString::new_static("1/3"),
        SpectrumSmoothing::Sixth => SharedString::new_static("1/6"),
        SpectrumSmoothing::Twelfth => SharedString::new_static("1/12"),
    }
}

fn frame_rate_label(rate: SpectrumFrameRate) -> SharedString {
    match rate {
        SpectrumFrameRate::HighRefresh => SharedString::new_static("120 fps"),
        SpectrumFrameRate::Smooth => SharedString::new_static("60 fps"),
        SpectrumFrameRate::Efficient => SharedString::new_static("30 fps"),
    }
}

fn choice<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &'static [T],
    current: T,
    label: fn(T) -> SharedString,
    save: fn(&mut SettingsStore, T) -> anyhow::Result<()>,
) -> ButtonGroup {
    let mut group = ButtonGroup::new(id).small();
    for (ix, &option) in options.iter().enumerate() {
        group = group.child(
            Button::new((id, ix))
                .label(label(option))
                .selected(option == current),
        );
    }
    group.on_click(move |clicks: &Vec<usize>, _, cx| {
        let Some(&option) = clicks.first().and_then(|&ix| options.get(ix)) else {
            return;
        };
        if let Err(e) = save(cx.global_mut::<SettingsStore>(), option) {
            notify_save_error(cx, e);
        }
    })
}

/// The backdrop's two sliders (Settings → Appearance → Spectrum). `MainView`
/// owns them with their subscriptions, like the cover blur's sliders.
pub struct BackdropSliders {
    pub blur: Entity<SliderState>,
    pub opacity: Entity<SliderState>,
    _subscriptions: [Subscription; 4],
}

impl BackdropSliders {
    pub fn new<V: 'static>(cx: &mut Context<V>) -> Self {
        let (blur, blur_subs) = slider(
            cx,
            SPECTRUM_BACKDROP_BLUR_MIN..=SPECTRUM_BACKDROP_BLUR_MAX,
            SettingsStore::spectrum_backdrop_blur,
            SettingsStore::set_spectrum_backdrop_blur,
        );
        let (opacity, opacity_subs) = slider(
            cx,
            SPECTRUM_BACKDROP_OPACITY_MIN..=SPECTRUM_BACKDROP_OPACITY_MAX,
            SettingsStore::spectrum_backdrop_opacity,
            SettingsStore::set_spectrum_backdrop_opacity,
        );
        let [a, b] = blur_subs;
        let [c, d] = opacity_subs;
        Self {
            blur,
            opacity,
            _subscriptions: [a, b, c, d],
        }
    }
}

fn slider<V: 'static>(
    cx: &mut Context<V>,
    range: std::ops::RangeInclusive<f32>,
    read: fn(&SettingsStore) -> f32,
    save: fn(&mut SettingsStore, f32) -> anyhow::Result<()>,
) -> (Entity<SliderState>, [Subscription; 2]) {
    let saved = read(cx.global::<SettingsStore>());
    let state = cx.new(|_| {
        SliderState::new()
            .min(*range.start())
            .max(*range.end())
            .step(1.)
            .default_value(saved)
    });
    let observe = cx.observe(&state, |_, _, cx| cx.notify());
    let subscription = cx.subscribe(&state, move |_, _, event: &SliderEvent, cx| {
        let SliderEvent::Change(value) = event else {
            return;
        };
        if let Err(e) = save(cx.global_mut::<SettingsStore>(), value.start()) {
            notify_save_error(cx, e);
        }
    });
    (state, [observe, subscription])
}

pub fn settings_group(
    backdrop_blur: Entity<SliderState>,
    backdrop_opacity: Entity<SliderState>,
    cx: &App,
) -> SettingGroup {
    let s = spectrum_strings();
    let ts = track_spectrum_strings();
    let backdrop_on = cx.global::<SettingsStore>().spectrum_backdrop();
    let group = SettingGroup::new()
        .title(s.title.clone())
        .description(s.about.clone())
        .item(
            SettingItem::new(
                ts.setting_label.clone(),
                SettingField::render(|_window, cx: &mut App| {
                    let enabled = cx.global::<SettingsStore>().track_spectrum_preview();
                    h_flex().items_center().justify_end().child(
                        Switch::new("track-spectrum-preview-toggle")
                            .checked(enabled)
                            .on_click(|on, _, cx| {
                                if let Err(e) = cx
                                    .global_mut::<SettingsStore>()
                                    .set_track_spectrum_preview(*on)
                                {
                                    notify_save_error(cx, e);
                                }
                            }),
                    )
                }),
            )
            .description(ts.setting_desc.clone()),
        )
        .item(
            SettingItem::new(
                s.style.clone(),
                SettingField::render(|_window, cx: &mut App| {
                    let current =
                        super::effective_style(cx.global::<SettingsStore>().spectrum_style(), cx);
                    let styles = available_styles(cx);
                    let mut row = h_flex().flex_wrap().gap_1();
                    for (ix, &option) in styles.iter().enumerate() {
                        row = row.child(
                            Button::new(("spectrum-style", ix))
                                .small()
                                .label(style_label(option))
                                .selected(option == current)
                                .on_click(move |_, _, cx| {
                                    if let Err(e) =
                                        cx.global_mut::<SettingsStore>().set_spectrum_style(option)
                                    {
                                        notify_save_error(cx, e);
                                    }
                                }),
                        );
                    }
                    row
                }),
            )
            .layout(Axis::Vertical)
            .description(s.style_desc.clone()),
        )
        .item(
            SettingItem::new(
                s.tilt.clone(),
                SettingField::render(|_window, cx: &mut App| {
                    let current = cx.global::<SettingsStore>().spectrum_tilt();
                    h_flex().items_center().justify_end().child(choice(
                        "spectrum-tilt",
                        &TILTS,
                        current,
                        tilt_label,
                        SettingsStore::set_spectrum_tilt,
                    ))
                }),
            )
            .description(s.tilt_desc.clone()),
        )
        .item(
            SettingItem::new(
                s.smoothing.clone(),
                SettingField::render(|_window, cx: &mut App| {
                    let current = cx.global::<SettingsStore>().spectrum_smoothing();
                    h_flex().items_center().justify_end().child(choice(
                        "spectrum-smoothing",
                        &SMOOTHINGS,
                        current,
                        smoothing_label,
                        SettingsStore::set_spectrum_smoothing,
                    ))
                }),
            )
            .description(s.smoothing_desc.clone()),
        )
        .item(
            SettingItem::new(
                s.frame_rate.clone(),
                SettingField::render(|_window, cx: &mut App| {
                    let current = cx.global::<SettingsStore>().spectrum_frame_rate();
                    h_flex().items_center().justify_end().child(choice(
                        "spectrum-frame-rate",
                        &FRAME_RATES,
                        current,
                        frame_rate_label,
                        SettingsStore::set_spectrum_frame_rate,
                    ))
                }),
            )
            .description(s.frame_rate_desc.clone()),
        )
        .item(
            SettingItem::new(
                s.backdrop.clone(),
                SettingField::render(|_window, cx: &mut App| {
                    let enabled = cx.global::<SettingsStore>().spectrum_backdrop();
                    h_flex().items_center().justify_end().child(
                        Switch::new("spectrum-backdrop-toggle")
                            .checked(enabled)
                            .on_click(|on, _, cx| {
                                if let Err(e) =
                                    cx.global_mut::<SettingsStore>().set_spectrum_backdrop(*on)
                                {
                                    notify_save_error(cx, e);
                                }
                            }),
                    )
                }),
            )
            .description(s.backdrop_desc.clone()),
        );
    if !backdrop_on {
        return group;
    }
    group
        .item(
            SettingItem::new(
                s.backdrop_blur.clone(),
                SettingField::render(move |_window, _cx: &mut App| {
                    h_flex()
                        .items_center()
                        .justify_end()
                        .child(div().w(px(160.)).child(Slider::new(&backdrop_blur)))
                }),
            )
            .description(s.backdrop_blur_desc.clone()),
        )
        .item(
            SettingItem::new(
                s.backdrop_opacity.clone(),
                SettingField::render(move |_window, _cx: &mut App| {
                    h_flex()
                        .items_center()
                        .justify_end()
                        .child(div().w(px(160.)).child(Slider::new(&backdrop_opacity)))
                }),
            )
            .description(s.backdrop_opacity_desc.clone()),
        )
}
