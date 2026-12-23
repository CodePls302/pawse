//! Quick spectrum menu for Cover view: a small translucent panel that changes
//! the spectrum's style, colour, height, smoothing and backdrop live, without opening
//! Settings. Every choice is saved like the Settings page saves it, so the
//! spectrum (which observes the settings) redraws at once.

use gpui::{
    App, Div, ElementId, Hsla, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, canvas, div, linear_color_stop, linear_gradient,
    px,
};
use gpui_component::{ActiveTheme, h_flex, v_flex};
use ui_components::cyber;

use super::paint::hue;
use super::settings::{SMOOTHINGS, available_styles, smoothing_label, style_label};
use crate::settings_store::{
    CoverArt3DStyle, SettingsStore, SpectrumColor, SpectrumGain, notify_save_error,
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

fn cyber_heading(
    index: &'static str,
    text: &'static str,
    mono: SharedString,
    c: cyber::CyberChrome,
) -> Div {
    h_flex()
        .items_center()
        .gap_1p5()
        .child(
            div()
                .text_xs()
                .font_family(mono.clone())
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(c.signal)
                .child(index),
        )
        .child(
            div()
                .text_xs()
                .font_family(mono)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(c.muted_fg)
                .child(text),
        )
        .child(div().flex_1().h(px(1.)).bg(c.border.opacity(0.75)))
}

#[derive(Clone, Copy)]
struct ChipColors {
    accent: Hsla,
    on_accent: Hsla,
    idle_bg: Hsla,
    hover_bg: Hsla,
    idle_fg: Hsla,
    border: Option<Hsla>,
    squared: bool,
}

fn chip(
    id: impl Into<ElementId>,
    label: SharedString,
    selected: bool,
    colors: ChipColors,
    on_click: impl Fn(&mut App) + 'static,
) -> impl IntoElement {
    let base = div()
        .id(id)
        .px_2()
        .py(px(3.))
        .text_xs()
        .cursor_pointer()
        .when_else(colors.squared, |d| d.rounded(px(0.)), |d| d.rounded(px(7.)));
    let base = if let Some(border) = colors.border {
        base.border_1()
            .border_color(if selected { colors.accent } else { border })
    } else {
        base
    };
    base.when_else(
        selected,
        |d| d.bg(colors.accent).text_color(colors.on_accent),
        |d| {
            d.bg(colors.idle_bg)
                .text_color(colors.idle_fg)
                .hover(move |s| s.bg(colors.hover_bg))
        },
    )
    .on_click(move |_, _, cx| on_click(cx))
    .child(label)
}

fn swatch(
    color: SpectrumColor,
    selected: bool,
    theme: Hsla,
    cyber_chrome: Option<cyber::CyberChrome>,
) -> impl IntoElement {
    let size = 22.;
    let squared = cyber_chrome.is_some();
    let fill =
        div()
            .size(px(size - 6.))
            .when_else(squared, |d| d.rounded(px(0.)), |d| d.rounded_full());
    let fill = match color {
        SpectrumColor::Theme => fill.bg(theme),
        SpectrumColor::Rainbow => fill.bg(linear_gradient(
            90.,
            linear_color_stop(hue(0., 1.), 0.),
            linear_color_stop(hue(1., 1.), 1.),
        )),
        other => fill.bg(gpui::rgb(other.rgb().unwrap_or(0xffffff))),
    };
    let (sel_border, hover_bg) = if let Some(c) = cyber_chrome {
        (c.signal, c.surface)
    } else {
        (gpui::white().opacity(0.95), gpui::white().opacity(0.12))
    };
    div()
        .id(("spectrum-color", color as usize))
        .size(px(size))
        .flex()
        .items_center()
        .justify_center()
        .when_else(squared, |d| d.rounded(px(0.)), |d| d.rounded_full())
        .cursor_pointer()
        .border_2()
        .border_color(if selected {
            sel_border
        } else {
            gpui::transparent_black()
        })
        .hover(move |s| s.bg(hover_bg))
        .tooltip(move |window, cx| {
            gpui_component::tooltip::Tooltip::new(SharedString::new_static(color.name()))
                .build(window, cx)
        })
        .on_click(move |_, _, cx| save(cx, |s| s.set_spectrum_color(color)))
        .child(fill)
}

/// The panel; `window` and `cx` are the caller's.
pub fn panel(max_h: f32, _window: &mut Window, cx: &mut App) -> Div {
    let effective = crate::playlist_appearance::effective_spectrum(cx);
    let visible = effective.visible;
    let style = super::effective_style(effective.style, cx);
    let color = effective.color;
    let gain = effective.gain;
    let smoothing = effective.smoothing;
    let cyber_chrome = cyber::chrome(cx);
    let mono_family = cx.theme().mono_font_family.clone();
    let theme = Colors::primary(cx);
    let colors = if let Some(c) = cyber_chrome {
        ChipColors {
            accent: c.primary,
            on_accent: c.primary_fg,
            idle_bg: Colors::secondary(cx),
            hover_bg: Colors::muted(cx),
            idle_fg: c.fg,
            border: Some(c.border),
            squared: true,
        }
    } else {
        ChipColors {
            accent: Colors::primary(cx),
            on_accent: Colors::primary_foreground(cx),
            idle_bg: gpui::white().opacity(0.07),
            hover_bg: gpui::white().opacity(0.16),
            idle_fg: gpui::white().opacity(0.88),
            border: None,
            squared: false,
        }
    };

    let mut styles = h_flex().flex_wrap().gap_1();
    for (i, &s) in available_styles(cx).iter().enumerate() {
        styles = styles.child(chip(
            ("qm-style", i),
            style_label(s),
            s == style,
            colors,
            move |cx| {
                save(cx, |st| {
                    st.set_spectrum_style(s)?;
                    st.set_spectrum_visible(true)
                })
            },
        ));
    }
    let mut swatches = h_flex().flex_wrap().gap_1();
    for c in SpectrumColor::ALL {
        swatches = swatches.child(swatch(c, c == color, theme, cyber_chrome));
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
        smooth = smooth.child(chip(
            ("qm-smooth", i),
            smoothing_label(m),
            m == smoothing,
            colors,
            move |cx| save(cx, |s| s.set_spectrum_smoothing(m)),
        ));
    }
    let toggle = h_flex()
        .gap_1()
        .child(chip("qm-on", "On".into(), visible, colors, |cx| {
            save(cx, |s| s.set_spectrum_visible(true))
        }))
        .child(chip("qm-off", "Off".into(), !visible, colors, |cx| {
            save(cx, |s| s.set_spectrum_visible(false))
        }));

    let backdrop_on = effective.backdrop;
    let backdrop = h_flex()
        .gap_1()
        .child(chip(
            "qm-backdrop-on",
            "On".into(),
            backdrop_on,
            colors,
            |cx| save(cx, |s| s.set_spectrum_backdrop(true)),
        ))
        .child(chip(
            "qm-backdrop-off",
            "Off".into(),
            !backdrop_on,
            colors,
            |cx| save(cx, |s| s.set_spectrum_backdrop(false)),
        ));

    let art_3d_on = cx.global::<SettingsStore>().cover_art_3d_enabled();
    let art_3d_style = cx.global::<SettingsStore>().cover_art_3d_style();
    let mut art_3d_section = h_flex().flex_wrap().gap_1().child(chip(
        "qm-3d-off",
        "2D".into(),
        !art_3d_on,
        colors,
        |cx| save(cx, |s| s.set_cover_art_3d_enabled(false)),
    ));
    for (i, candidate) in CoverArt3DStyle::ALL.into_iter().enumerate() {
        art_3d_section = art_3d_section.child(chip(
            ("qm-3d-style", i),
            SharedString::new_static(candidate.label()),
            art_3d_on && art_3d_style == candidate,
            colors,
            move |cx| {
                save(cx, |s| {
                    s.set_cover_art_3d_style(candidate)?;
                    s.set_cover_art_3d_enabled(true)
                })
            },
        ));
    }

    let font_picker = crate::font_picker::picker(
        "qm-font",
        crate::font_picker::ChipStyle {
            idle_bg: colors.idle_bg,
            hover_bg: colors.hover_bg,
            idle_fg: colors.idle_fg,
            selected_bg: colors.accent,
            selected_fg: colors.on_accent,
        },
        13.,
        cx,
    );

    if let Some(c) = cyber_chrome {
        let surface_bg = c.popover.opacity(if c.is_dark { 0.94 } else { 0.97 });
        return v_flex()
            .relative()
            .w(px(PANEL_W))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, (), window, _| {
                        cyber::paint_chamfer(
                            bounds,
                            cyber::ChamferStyle {
                                cut_tr: 12.,
                                cut_bl: 8.,
                                fill: surface_bg,
                                border: Some((1., c.border)),
                            },
                            window,
                        );
                        cyber::paint_chamfer_sliver(bounds, 12., 2., 2., c.signal, window);
                        cyber::paint_mini_brackets(bounds, 9., 1.5, c.primary, c.signal, window);
                    },
                )
                .absolute()
                .inset_0(),
            )
            .child(
                v_flex()
                    .id("spectrum-quick-menu-scroll")
                    .relative()
                    .max_h(px(max_h.max(140.)))
                    .overflow_y_scroll()
                    .p_3()
                    .gap_3()
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(div().w(px(3.)).h(px(14.)).bg(c.primary))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_family(mono_family.clone())
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(c.fg)
                                            .child("SPECTRUM // DECK"),
                                    ),
                            )
                            .child(toggle),
                    )
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(cyber_heading("// 01", "STYLE", mono_family.clone(), c))
                            .child(styles),
                    )
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(cyber_heading("// 02", "COLOUR", mono_family.clone(), c))
                            .child(swatches),
                    )
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(cyber_heading("// 03", "HEIGHT", mono_family.clone(), c))
                            .child(heights),
                    )
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(cyber_heading("// 04", "SMOOTHING", mono_family.clone(), c))
                            .child(smooth),
                    )
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(cyber_heading("// 05", "BACKDROP", mono_family.clone(), c))
                            .child(backdrop),
                    )
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(cyber_heading(
                                "// 06",
                                "3D SONG ART",
                                mono_family.clone(),
                                c,
                            ))
                            .child(art_3d_section),
                    )
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(cyber_heading("// 07", "FONT", mono_family, c))
                            .child(font_picker),
                    ),
            );
    }

    v_flex()
        .w(px(PANEL_W))
        .rounded(px(14.))
        .bg(gpui::black().opacity(0.58))
        .border_1()
        .border_color(gpui::white().opacity(0.1))
        .shadow_lg()
        .child(
            v_flex()
                .id("spectrum-quick-menu-default-scroll")
                .max_h(px(max_h.max(140.)))
                .overflow_y_scroll()
                .p_3()
                .gap_3()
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
                    v_flex()
                        .gap_1p5()
                        .child(heading("BACKDROP"))
                        .child(backdrop),
                )
                .child(
                    v_flex()
                        .gap_1p5()
                        .child(heading("3D SONG ART"))
                        .child(art_3d_section),
                )
                .child(v_flex().gap_1p5().child(heading("FONT")).child(font_picker)),
        )
}

trait WhenElse: Sized {
    fn when_else(
        self,
        cond: bool,
        yes: impl FnOnce(Self) -> Self,
        no: impl FnOnce(Self) -> Self,
    ) -> Self {
        if cond { yes(self) } else { no(self) }
    }
}
impl<T> WhenElse for T {}
