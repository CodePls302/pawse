use gpui::prelude::FluentBuilder;
use gpui::{
    Anchor, AnyElement, App, AppContext, Context, ElementId, Entity, FontWeight, Hsla,
    InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window, div, linear_color_stop,
    linear_gradient, px,
};
use gpui_component::{
    Disableable, Sizable, WindowExt,
    button::{Button, ButtonVariants},
    dialog::{Cancel, Confirm, DialogFooter},
    h_flex,
    menu::{DropdownMenu, PopupMenuItem},
    slider::{Slider, SliderEvent, SliderState},
    tooltip::Tooltip,
    v_flex,
};
use music_library::PlaylistSummary;
use ui_components::cyber;
use ui_resources::i18n::playlist_features_strings;

use crate::localization::tr;
use crate::pickers::{theme_label, theme_options, theme_swatch_colors, theme_swatch_dots};
use crate::playlist_appearance::{PlaylistSpectrumOverride, apply_effective_theme};
use crate::services::Services;
use crate::settings_store::{
    SPECTRUM_BACKDROP_BLUR_DEFAULT, SPECTRUM_BACKDROP_BLUR_MAX, SPECTRUM_BACKDROP_BLUR_MIN,
    SPECTRUM_BACKDROP_OPACITY_DEFAULT, SPECTRUM_BACKDROP_OPACITY_MAX,
    SPECTRUM_BACKDROP_OPACITY_MIN, SpectrumColor, SpectrumFrameRate, SpectrumGain, SpectrumStyle,
    SpectrumTilt, ThemeChoice, apply_theme,
};
use crate::spectrum_view::paint::hue;
use crate::spectrum_view::settings::{
    SMOOTHINGS, STYLES, STYLES_CYBER, smoothing_label, style_label,
};
use crate::theme_colors::Colors;

const DIALOG_WIDTH: f32 = 560.;
const BODY_MAX_HEIGHT: f32 = 460.;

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

struct PlaylistAppearanceView {
    playlist_id: i64,
    playlist_name: SharedString,
    theme_override: Option<ThemeChoice>,
    spectrum: PlaylistSpectrumOverride,
    blur_slider: Entity<SliderState>,
    opacity_slider: Entity<SliderState>,
    _subs: [Subscription; 2],
}

impl PlaylistAppearanceView {
    fn new(playlist: PlaylistSummary, cx: &mut Context<Self>) -> Self {
        let theme_override = playlist
            .theme_override
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(ThemeChoice::from_key);
        let spectrum = PlaylistSpectrumOverride::parse_json(playlist.spectrum_override.as_deref());

        let initial_blur = spectrum
            .backdrop_blur
            .unwrap_or(SPECTRUM_BACKDROP_BLUR_DEFAULT)
            .clamp(SPECTRUM_BACKDROP_BLUR_MIN, SPECTRUM_BACKDROP_BLUR_MAX);
        let initial_opacity = spectrum
            .backdrop_opacity
            .unwrap_or(SPECTRUM_BACKDROP_OPACITY_DEFAULT)
            .clamp(SPECTRUM_BACKDROP_OPACITY_MIN, SPECTRUM_BACKDROP_OPACITY_MAX);

        let blur_slider = cx.new(|_| {
            SliderState::new()
                .min(SPECTRUM_BACKDROP_BLUR_MIN)
                .max(SPECTRUM_BACKDROP_BLUR_MAX)
                .step(1.)
                .default_value(initial_blur)
        });
        let opacity_slider = cx.new(|_| {
            SliderState::new()
                .min(SPECTRUM_BACKDROP_OPACITY_MIN)
                .max(SPECTRUM_BACKDROP_OPACITY_MAX)
                .step(1.)
                .default_value(initial_opacity)
        });

        let sub_blur = cx.subscribe(&blur_slider, |this, _, event: &SliderEvent, cx| {
            if let SliderEvent::Change(val) = event {
                this.spectrum.backdrop_blur = Some(val.start());
                cx.notify();
            }
        });
        let sub_opacity = cx.subscribe(&opacity_slider, |this, _, event: &SliderEvent, cx| {
            if let SliderEvent::Change(val) = event {
                this.spectrum.backdrop_opacity = Some(val.start());
                cx.notify();
            }
        });

        Self {
            playlist_id: playlist.id,
            playlist_name: playlist.name.into(),
            theme_override,
            spectrum,
            blur_slider,
            opacity_slider,
            _subs: [sub_blur, sub_opacity],
        }
    }

    fn has_any_override(&self) -> bool {
        self.theme_override.is_some() || !self.spectrum.is_empty()
    }

    fn reset_all(&mut self, cx: &mut Context<Self>) {
        self.theme_override = None;
        self.spectrum = PlaylistSpectrumOverride::default();
        cx.notify();
    }

    fn save(&self, cx: &mut Context<Self>) -> bool {
        let theme_key = self.theme_override.as_ref().map(ThemeChoice::as_key);
        let spectrum_json = self.spectrum.to_json_opt();
        cx.global::<Services>().library.set_playlist_appearance(
            self.playlist_id,
            theme_key.as_deref(),
            spectrum_json.as_deref(),
        );
        true
    }

    fn allows_cyber_style(&self, cx: &App) -> bool {
        match &self.theme_override {
            Some(ThemeChoice::Named(name)) => {
                cyber::CyberpunkTheme::from_theme_name(name).is_active()
            }
            Some(ThemeChoice::System) => false,
            None => cyber::is_active(cx),
        }
    }

    fn render_theme_dropdown(&self, border: Hsla, cx: &mut Context<Self>) -> AnyElement {
        let strings = playlist_features_strings();
        let current = self.theme_override.clone();
        let label = match &current {
            None => strings.appearance_app_default.clone(),
            Some(choice) => theme_label(choice),
        };
        let options = theme_options(cx);
        let entity = cx.entity().clone();
        let current_for_menu = current.clone();
        let default_label = strings.appearance_app_default.clone();
        let current_dots = current
            .as_ref()
            .and_then(|c| theme_swatch_dots(c, border, cx));

        h_flex()
            .w_full()
            .items_center()
            .gap_2()
            .child(
                div().flex_1().child(
                    Button::new("playlist-appearance-theme")
                        .small()
                        .w_full()
                        .label(label)
                        .dropdown_caret(true)
                        .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _, cx| {
                            let border = Colors::border(cx);
                            let entity_default = entity.clone();
                            let menu = menu.max_h(px(320.)).scrollable(true).item(
                                PopupMenuItem::element({
                                    let default_label = default_label.clone();
                                    move |_, _| {
                                        div()
                                            .id("pl-theme-opt-default")
                                            .w_full()
                                            .child(default_label.clone())
                                            .on_hover(|hovered, _, cx| {
                                                if *hovered {
                                                    apply_effective_theme(cx);
                                                }
                                            })
                                    }
                                })
                                .checked(current_for_menu.is_none())
                                .on_click(move |_, _, cx| {
                                    entity_default.update(cx, |this, cx| {
                                        this.theme_override = None;
                                        cx.notify();
                                    });
                                }),
                            );
                            options.iter().enumerate().fold(menu, |menu, (ix, choice)| {
                                let checked = current_for_menu.as_ref() == Some(choice);
                                let opt_label = theme_label(choice);
                                let swatches = theme_swatch_colors(choice, cx);
                                let preview = choice.clone();
                                let pick = choice.clone();
                                let entity_pick = entity.clone();
                                menu.item(
                                    PopupMenuItem::element(move |_, _| {
                                        let preview = preview.clone();
                                        let dots = swatches.map(|(bg, primary, fg)| {
                                            let dot = |color: Hsla| {
                                                div()
                                                    .size(px(9.))
                                                    .rounded_full()
                                                    .bg(color)
                                                    .border_1()
                                                    .border_color(border.opacity(0.65))
                                            };
                                            h_flex()
                                                .flex_shrink_0()
                                                .items_center()
                                                .gap(px(2.))
                                                .child(dot(bg))
                                                .child(dot(primary))
                                                .child(dot(fg))
                                        });
                                        h_flex()
                                            .id(("pl-theme-opt", ix))
                                            .w_full()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .child(opt_label.clone())
                                            .children(dots)
                                            .on_hover(move |hovered, _, cx| {
                                                if *hovered {
                                                    apply_theme(&preview, cx);
                                                }
                                            })
                                    })
                                    .checked(checked)
                                    .on_click(
                                        move |_, _, cx| {
                                            entity_pick.update(cx, |this, cx| {
                                                this.theme_override = Some(pick.clone());
                                                cx.notify();
                                            });
                                        },
                                    ),
                                )
                            })
                        })
                        .on_open_change(|open, _, cx| {
                            if !*open {
                                apply_effective_theme(cx);
                            }
                        }),
                ),
            )
            .children(current_dots)
            .into_any_element()
    }
}

#[derive(Clone, Copy)]
struct ChipStyle {
    primary: Hsla,
    primary_fg: Hsla,
    idle_bg: Hsla,
    hover_bg: Hsla,
    fg: Hsla,
    border: Hsla,
}

fn chip(
    id: impl Into<ElementId>,
    label: SharedString,
    selected: bool,
    style: ChipStyle,
    on_click: impl Fn(&mut App) + 'static,
) -> AnyElement {
    let base = div()
        .id(id)
        .px_2()
        .py(px(3.))
        .rounded(px(6.))
        .border_1()
        .text_xs()
        .cursor_pointer()
        .on_click(move |_, _, cx| on_click(cx))
        .child(label);
    if selected {
        base.bg(style.primary)
            .border_color(style.primary)
            .text_color(style.primary_fg)
            .into_any_element()
    } else {
        base.bg(style.idle_bg)
            .border_color(style.border)
            .text_color(style.fg)
            .hover(move |s| s.bg(style.hover_bg))
            .into_any_element()
    }
}

fn tri_bool_row(
    id_prefix: &'static str,
    title: impl Into<SharedString>,
    current: Option<bool>,
    style: ChipStyle,
    muted_fg: Hsla,
    on_change: impl Fn(Option<bool>, &mut App) + Clone + 'static,
) -> AnyElement {
    let c0 = on_change.clone();
    let c1 = on_change.clone();
    let c2 = on_change;
    h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap_3()
        .child(div().text_xs().text_color(muted_fg).child(title.into()))
        .child(
            h_flex()
                .gap_1()
                .child(chip(
                    (id_prefix, 0usize),
                    SharedString::new_static("Default"),
                    current.is_none(),
                    style,
                    move |cx| c0(None, cx),
                ))
                .child(chip(
                    (id_prefix, 1usize),
                    SharedString::new_static("On"),
                    current == Some(true),
                    style,
                    move |cx| c1(Some(true), cx),
                ))
                .child(chip(
                    (id_prefix, 2usize),
                    SharedString::new_static("Off"),
                    current == Some(false),
                    style,
                    move |cx| c2(Some(false), cx),
                )),
        )
        .into_any_element()
}

fn tilt_label(tilt: SpectrumTilt) -> SharedString {
    match tilt {
        SpectrumTilt::Off => SharedString::new_static("Off"),
        SpectrumTilt::Gentle => SharedString::new_static("3 dB"),
        SpectrumTilt::Standard => SharedString::new_static("4.5 dB"),
    }
}

fn frame_rate_label(rate: SpectrumFrameRate) -> SharedString {
    match rate {
        SpectrumFrameRate::HighRefresh => SharedString::new_static("120 fps"),
        SpectrumFrameRate::Smooth => SharedString::new_static("60 fps"),
        SpectrumFrameRate::Efficient => SharedString::new_static("30 fps"),
    }
}

impl Render for PlaylistAppearanceView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let strings = playlist_features_strings();
        let fg = Colors::foreground(cx);
        let muted_fg = Colors::muted_foreground(cx);
        let border = Colors::border(cx);
        let primary = Colors::primary(cx);
        let surface = Colors::group_box(cx);
        let chip_style = ChipStyle {
            primary,
            primary_fg: Colors::primary_foreground(cx),
            idle_bg: Colors::secondary(cx),
            hover_bg: Colors::muted(cx),
            fg,
            border,
        };

        let styles: &[SpectrumStyle] = if self.allows_cyber_style(cx) {
            &STYLES_CYBER
        } else {
            &STYLES
        };
        let mut style_chips = h_flex().flex_wrap().gap_1();
        {
            let entity = cx.entity().clone();
            style_chips = style_chips.child(chip(
                "pl-spec-style-default",
                SharedString::new_static("Default"),
                self.spectrum.style.is_none(),
                chip_style,
                move |cx| {
                    entity.update(cx, |this, cx| {
                        this.spectrum.style = None;
                        cx.notify();
                    });
                },
            ));
        }
        for (ix, &st) in styles.iter().enumerate() {
            let entity = cx.entity().clone();
            style_chips = style_chips.child(chip(
                ("pl-spec-style", ix),
                style_label(st),
                self.spectrum.style == Some(st),
                chip_style,
                move |cx| {
                    entity.update(cx, |this, cx| {
                        this.spectrum.style = Some(st);
                        cx.notify();
                    });
                },
            ));
        }

        let mut color_swatches = h_flex().flex_wrap().items_center().gap_1p5();
        {
            let entity = cx.entity().clone();
            color_swatches = color_swatches.child(chip(
                "pl-spec-color-default",
                SharedString::new_static("Default"),
                self.spectrum.color.is_none(),
                chip_style,
                move |cx| {
                    entity.update(cx, |this, cx| {
                        this.spectrum.color = None;
                        cx.notify();
                    });
                },
            ));
        }
        for (ix, color) in SpectrumColor::ALL.into_iter().enumerate() {
            let selected = self.spectrum.color == Some(color);
            let entity = cx.entity().clone();
            let fill = div().size(px(16.)).rounded_full();
            let fill = match color {
                SpectrumColor::Theme => fill.bg(primary),
                SpectrumColor::Rainbow => fill.bg(linear_gradient(
                    90.,
                    linear_color_stop(hue(0., 1.), 0.),
                    linear_color_stop(hue(1., 1.), 1.),
                )),
                other => fill.bg(gpui::rgb(other.rgb().unwrap_or(0xffffff))),
            };
            color_swatches = color_swatches.child(
                div()
                    .id(("pl-spec-color", ix))
                    .size(px(22.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .border_2()
                    .border_color(if selected {
                        primary
                    } else {
                        gpui::transparent_black()
                    })
                    .hover(move |s| s.bg(chip_style.hover_bg))
                    .tooltip(move |window, cx| {
                        Tooltip::new(SharedString::new_static(color.name())).build(window, cx)
                    })
                    .on_click(move |_, _, cx| {
                        entity.update(cx, |this, cx| {
                            this.spectrum.color = Some(color);
                            cx.notify();
                        });
                    })
                    .child(fill),
            );
        }

        let mut gain_chips = h_flex().flex_wrap().gap_1();
        {
            let entity = cx.entity().clone();
            gain_chips = gain_chips.child(chip(
                "pl-spec-gain-default",
                SharedString::new_static("Default"),
                self.spectrum.gain.is_none(),
                chip_style,
                move |cx| {
                    entity.update(cx, |this, cx| {
                        this.spectrum.gain = None;
                        cx.notify();
                    });
                },
            ));
        }
        for (ix, g) in SpectrumGain::ALL.into_iter().enumerate() {
            let entity = cx.entity().clone();
            gain_chips = gain_chips.child(chip(
                ("pl-spec-gain", ix),
                SharedString::new_static(g.name()),
                self.spectrum.gain == Some(g),
                chip_style,
                move |cx| {
                    entity.update(cx, |this, cx| {
                        this.spectrum.gain = Some(g);
                        cx.notify();
                    });
                },
            ));
        }

        let mut tilt_chips = h_flex().flex_wrap().gap_1();
        {
            let entity = cx.entity().clone();
            tilt_chips = tilt_chips.child(chip(
                "pl-spec-tilt-default",
                SharedString::new_static("Default"),
                self.spectrum.tilt.is_none(),
                chip_style,
                move |cx| {
                    entity.update(cx, |this, cx| {
                        this.spectrum.tilt = None;
                        cx.notify();
                    });
                },
            ));
        }
        for (ix, &t) in TILTS.iter().enumerate() {
            let entity = cx.entity().clone();
            tilt_chips = tilt_chips.child(chip(
                ("pl-spec-tilt", ix),
                tilt_label(t),
                self.spectrum.tilt == Some(t),
                chip_style,
                move |cx| {
                    entity.update(cx, |this, cx| {
                        this.spectrum.tilt = Some(t);
                        cx.notify();
                    });
                },
            ));
        }

        let mut smoothing_chips = h_flex().flex_wrap().gap_1();
        {
            let entity = cx.entity().clone();
            smoothing_chips = smoothing_chips.child(chip(
                "pl-spec-smooth-default",
                SharedString::new_static("Default"),
                self.spectrum.smoothing.is_none(),
                chip_style,
                move |cx| {
                    entity.update(cx, |this, cx| {
                        this.spectrum.smoothing = None;
                        cx.notify();
                    });
                },
            ));
        }
        for (ix, &sm) in SMOOTHINGS.iter().enumerate() {
            let entity = cx.entity().clone();
            smoothing_chips = smoothing_chips.child(chip(
                ("pl-spec-smooth", ix),
                smoothing_label(sm),
                self.spectrum.smoothing == Some(sm),
                chip_style,
                move |cx| {
                    entity.update(cx, |this, cx| {
                        this.spectrum.smoothing = Some(sm);
                        cx.notify();
                    });
                },
            ));
        }

        let mut fps_chips = h_flex().flex_wrap().gap_1();
        {
            let entity = cx.entity().clone();
            fps_chips = fps_chips.child(chip(
                "pl-spec-fps-default",
                SharedString::new_static("Default"),
                self.spectrum.frame_rate.is_none(),
                chip_style,
                move |cx| {
                    entity.update(cx, |this, cx| {
                        this.spectrum.frame_rate = None;
                        cx.notify();
                    });
                },
            ));
        }
        for (ix, &rate) in FRAME_RATES.iter().enumerate() {
            let entity = cx.entity().clone();
            fps_chips = fps_chips.child(chip(
                ("pl-spec-fps", ix),
                frame_rate_label(rate),
                self.spectrum.frame_rate == Some(rate),
                chip_style,
                move |cx| {
                    entity.update(cx, |this, cx| {
                        this.spectrum.frame_rate = Some(rate);
                        cx.notify();
                    });
                },
            ));
        }

        let entity_vis = cx.entity().clone();
        let entity_bg = cx.entity().clone();
        let entity_dock = cx.entity().clone();
        let entity_blur_def = cx.entity().clone();
        let entity_blur_cus = cx.entity().clone();
        let entity_op_def = cx.entity().clone();
        let entity_op_cus = cx.entity().clone();

        let blur_custom = self.spectrum.backdrop_blur.is_some();
        let opacity_custom = self.spectrum.backdrop_opacity.is_some();
        let blur_label: SharedString = match self.spectrum.backdrop_blur {
            Some(v) => format!("Backdrop blur ({:.0} px)", v).into(),
            None => "Backdrop blur".into(),
        };
        let opacity_label: SharedString = match self.spectrum.backdrop_opacity {
            Some(v) => format!("Backdrop opacity ({:.0}%)", v).into(),
            None => "Backdrop opacity".into(),
        };

        v_flex()
            .id("playlist-appearance-scroll")
            .max_h(px(BODY_MAX_HEIGHT))
            .overflow_y_scroll()
            .pr_1()
            .gap_4()
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(fg)
                            .child(self.playlist_name.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted_fg)
                            .child(strings.appearance_hint.clone()),
                    ),
            )
            .child(
                v_flex()
                    .p_3()
                    .gap_2()
                    .rounded(px(8.))
                    .bg(surface)
                    .border_1()
                    .border_color(border)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(muted_fg)
                            .child("THEME"),
                    )
                    .child(self.render_theme_dropdown(border, cx)),
            )
            .child(
                v_flex()
                    .p_3()
                    .gap_3()
                    .rounded(px(8.))
                    .bg(surface)
                    .border_1()
                    .border_color(border)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(muted_fg)
                            .child("SPECTRUM SETTINGS"),
                    )
                    .child(tri_bool_row(
                        "pl-spec-vis",
                        "Cover view spectrum",
                        self.spectrum.visible,
                        chip_style,
                        muted_fg,
                        move |val, cx| {
                            entity_vis.update(cx, |this, cx| {
                                this.spectrum.visible = val;
                                cx.notify();
                            });
                        },
                    ))
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(div().text_xs().text_color(muted_fg).child("Style"))
                            .child(style_chips),
                    )
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(div().text_xs().text_color(muted_fg).child("Color"))
                            .child(color_swatches),
                    )
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(div().text_xs().text_color(muted_fg).child("Height / gain"))
                            .child(gain_chips),
                    )
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(div().text_xs().text_color(muted_fg).child("Tilt"))
                            .child(tilt_chips),
                    )
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(div().text_xs().text_color(muted_fg).child("Smoothing"))
                            .child(smoothing_chips),
                    )
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(div().text_xs().text_color(muted_fg).child("Frame rate"))
                            .child(fps_chips),
                    )
                    .child(tri_bool_row(
                        "pl-spec-backdrop",
                        "Window spectrum backdrop",
                        self.spectrum.backdrop,
                        chip_style,
                        muted_fg,
                        move |val, cx| {
                            entity_bg.update(cx, |this, cx| {
                                this.spectrum.backdrop = val;
                                cx.notify();
                            });
                        },
                    ))
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(div().text_xs().text_color(muted_fg).child(blur_label))
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .child(chip(
                                                "pl-spec-blur-def",
                                                SharedString::new_static("Default"),
                                                !blur_custom,
                                                chip_style,
                                                move |cx| {
                                                    entity_blur_def.update(cx, |this, cx| {
                                                        this.spectrum.backdrop_blur = None;
                                                        cx.notify();
                                                    });
                                                },
                                            ))
                                            .child(chip(
                                                "pl-spec-blur-cus",
                                                SharedString::new_static("Custom"),
                                                blur_custom,
                                                chip_style,
                                                move |cx| {
                                                    entity_blur_cus.update(cx, |this, cx| {
                                                        let val = this
                                                            .blur_slider
                                                            .read(cx)
                                                            .value()
                                                            .start();
                                                        this.spectrum.backdrop_blur = Some(val);
                                                        cx.notify();
                                                    });
                                                },
                                            )),
                                    ),
                            )
                            .when(blur_custom, |col| col.child(Slider::new(&self.blur_slider))),
                    )
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div().text_xs().text_color(muted_fg).child(opacity_label),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .child(chip(
                                                "pl-spec-op-def",
                                                SharedString::new_static("Default"),
                                                !opacity_custom,
                                                chip_style,
                                                move |cx| {
                                                    entity_op_def.update(cx, |this, cx| {
                                                        this.spectrum.backdrop_opacity = None;
                                                        cx.notify();
                                                    });
                                                },
                                            ))
                                            .child(chip(
                                                "pl-spec-op-cus",
                                                SharedString::new_static("Custom"),
                                                opacity_custom,
                                                chip_style,
                                                move |cx| {
                                                    entity_op_cus.update(cx, |this, cx| {
                                                        let val = this
                                                            .opacity_slider
                                                            .read(cx)
                                                            .value()
                                                            .start();
                                                        this.spectrum.backdrop_opacity = Some(val);
                                                        cx.notify();
                                                    });
                                                },
                                            )),
                                    ),
                            )
                            .when(opacity_custom, |col| {
                                col.child(Slider::new(&self.opacity_slider))
                            }),
                    )
                    .child(tri_bool_row(
                        "pl-spec-dock",
                        "Highlighted track spectral dock",
                        self.spectrum.track_spectrum_preview,
                        chip_style,
                        muted_fg,
                        move |val, cx| {
                            entity_dock.update(cx, |this, cx| {
                                this.spectrum.track_spectrum_preview = val;
                                cx.notify();
                            });
                        },
                    )),
            )
    }
}

pub fn open_playlist_appearance_dialog(
    playlist: PlaylistSummary,
    window: &mut Window,
    cx: &mut App,
) {
    let view = cx.new(|cx| PlaylistAppearanceView::new(playlist, cx));
    let strings = playlist_features_strings();
    window.open_dialog(cx, move |dialog, _, cx| {
        let has_overrides = view.read(cx).has_any_override();
        let resetter = view.clone();
        let saver = view.clone();
        dialog
            .w(px(DIALOG_WIDTH))
            .close_button(false)
            .title(strings.appearance_dialog_title.clone())
            .child(view.clone())
            .footer(
                DialogFooter::new()
                    .child(
                        div().flex_1().child(
                            Button::new("playlist-appearance-reset")
                                .ghost()
                                .small()
                                .disabled(!has_overrides)
                                .label(strings.appearance_reset.clone())
                                .on_click(move |_, _, cx| {
                                    resetter.update(cx, |this, cx| this.reset_all(cx));
                                }),
                        ),
                    )
                    .child(
                        Button::new("playlist-appearance-cancel")
                            .label(tr().cancel.clone())
                            .on_click(|_, window, cx| {
                                apply_effective_theme(cx);
                                window.dispatch_action(Box::new(Cancel), cx);
                            }),
                    )
                    .child(
                        Button::new("playlist-appearance-save")
                            .label(strings.save.clone())
                            .primary()
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(Confirm { secondary: false }), cx)
                            }),
                    ),
            )
            .on_ok(move |_, _, cx| saver.update(cx, |this, cx| this.save(cx)))
            .on_cancel(|_, _, cx| {
                apply_effective_theme(cx);
                true
            })
    });
}
