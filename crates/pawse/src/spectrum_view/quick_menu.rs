//! Quick spectrum menu for Cover view: a small translucent panel that changes
//! the spectrum's style, colour, height and smoothing live, without opening
//! Settings. Every choice is saved like the Settings page saves it, so the
//! spectrum (which observes the settings) redraws at once.

use gpui::{
    App, Div, ElementId, Hsla, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, linear_color_stop, linear_gradient, px,
};
use gpui_component::{h_flex, v_flex};

use super::paint::hue;
use super::settings::{smoothing_label, style_label, STYLES, SMOOTHINGS};
use crate::settings_store::{
    SettingsStore, SpectrumColor, SpectrumGain, notify_save_error,
};
use crate::theme_colors::Colors;

pub const PANEL_W: f32 = 312.;

fn save(cx: &mut App, f: impl FnOnce(&mut SettingsStore) -> anyhow::Result<()>) {
    if let Err(e) = f(cx.global_mut::<SettingsStore>()) {
        notify_save_error(cx, e);
    }
}

fn heading(text: &'static str) -> Div {
    div()
        .text_xs()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(gpui::white().opacity(0.55))
        .child(text)
}

#[derive(Clone, Copy)]
struct ChipColors {
    accent: Hsla,
    on_accent: Hsla,
}

fn chip(
    id: impl Into<ElementId>,
    label: SharedString,
    selected: bool,
    colors: ChipColors,
    on_click: impl Fn(&mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px_2()
        .py(px(3.))
        .rounded(px(7.))
        .text_xs()
        .cursor_pointer()
        .when_else(
            selected,
            |d| d.bg(colors.accent).text_color(colors.on_accent),
            |d| {
                d.bg(gpui::white().opacity(0.07))
                    .text_color(gpui::white().opacity(0.88))
                    .hover(|s| s.bg(gpui::white().opacity(0.16)))
            },
        )
        .on_click(move |_, _, cx| on_click(cx))
        .child(label)
}

fn swatch(color: SpectrumColor, selected: bool, theme: Hsla) -> impl IntoElement {
    let size = 22.;
    let fill = div().size(px(size - 6.)).rounded_full();
    let fill = match color {
        SpectrumColor::Theme => fill.bg(theme),
        SpectrumColor::Rainbow => fill.bg(linear_gradient(
            90.,
            linear_color_stop(hue(0., 1.), 0.),
            linear_color_stop(hue(1., 1.), 1.),
        )),
        other => fill.bg(gpui::rgb(other.rgb().unwrap_or(0xffffff))),
    };
    div()
        .id(("spectrum-color", color as usize))
        .size(px(size))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .border_2()
        .border_color(if selected {
            gpui::white().opacity(0.95)
        } else {
            gpui::transparent_black()
        })
        .hover(|s| s.bg(gpui::white().opacity(0.12)))
        .tooltip(move |window, cx| {
            gpui_component::tooltip::Tooltip::new(SharedString::new_static(color.name())).build(window, cx)
        })
        .on_click(move |_, _, cx| save(cx, |s| s.set_spectrum_color(color)))
        .child(fill)
}

/// The panel; `window` and `cx` are the caller's.
pub fn panel(_window: &mut Window, cx: &mut App) -> Div {
    let store = cx.global::<SettingsStore>();
    let visible = store.spectrum_visible();
    let style = store.spectrum_style();
    let color = store.spectrum_color();
    let gain = store.spectrum_gain();
    let smoothing = store.spectrum_smoothing();
    let colors = ChipColors {
        accent: Colors::primary(cx),
        on_accent: Colors::primary_foreground(cx),
    };
    let theme = Colors::primary(cx);

    let mut styles = h_flex().flex_wrap().gap_1();
    for (i, &s) in STYLES.iter().enumerate() {
        styles = styles.child(chip(("qm-style", i), style_label(s), s == style, colors, move |cx| {
            save(cx, |st| {
                st.set_spectrum_style(s)?;
                st.set_spectrum_visible(true)
            })
        }));
    }
    let mut swatches = h_flex().flex_wrap().gap_1();
    for c in SpectrumColor::ALL {
        swatches = swatches.child(swatch(c, c == color, theme));
    }
    let mut heights = h_flex().gap_1();
    for (i, g) in SpectrumGain::ALL.into_iter().enumerate() {
        heights = heights.child(chip(
            ("qm-gain", i),
            SharedString::new_static(g.name()),
            g == gain,
            colors,
            move |cx| save(cx, |s| s.set_spectrum_gain(g)),
        ));
    }
    let mut smooth = h_flex().gap_1();
    for (i, &m) in SMOOTHINGS.iter().enumerate() {
        smooth = smooth.child(chip(("qm-smooth", i), smoothing_label(m), m == smoothing, colors, move |cx| {
            save(cx, |s| s.set_spectrum_smoothing(m))
        }));
    }
    let toggle = h_flex()
        .gap_1()
        .child(chip("qm-on", "On".into(), visible, colors, |cx| {
            save(cx, |s| s.set_spectrum_visible(true))
        }))
        .child(chip("qm-off", "Off".into(), !visible, colors, |cx| {
            save(cx, |s| s.set_spectrum_visible(false))
        }));

    v_flex()
        .w(px(PANEL_W))
        .p_3()
        .gap_3()
        .rounded(px(14.))
        .bg(gpui::black().opacity(0.58))
        .border_1()
        .border_color(gpui::white().opacity(0.1))
        .shadow_lg()
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .text_sm()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(gpui::white().opacity(0.92))
                        .child("Spectrum"),
                )
                .child(toggle),
        )
        .child(v_flex().gap_1p5().child(heading("STYLE")).child(styles))
        .child(v_flex().gap_1p5().child(heading("COLOUR")).child(swatches))
        .child(v_flex().gap_1p5().child(heading("HEIGHT")).child(heights))
        .child(v_flex().gap_1p5().child(heading("SMOOTHING")).child(smooth))
        .child(
            v_flex().gap_1p5().child(heading("FONT")).child(crate::font_picker::picker(
                "qm-font",
                crate::font_picker::ChipStyle {
                    idle_bg: gpui::white().opacity(0.07),
                    hover_bg: gpui::white().opacity(0.16),
                    idle_fg: gpui::white().opacity(0.88),
                    selected_bg: colors.accent,
                    selected_fg: colors.on_accent,
                },
                13.,
                cx,
            )),
        )
}

trait WhenElse: Sized {
    fn when_else(self, cond: bool, yes: impl FnOnce(Self) -> Self, no: impl FnOnce(Self) -> Self) -> Self {
        if cond { yes(self) } else { no(self) }
    }
}
impl<T> WhenElse for T {}
