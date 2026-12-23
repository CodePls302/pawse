//! Compact, non-layout-shifting spectral graph dock anchored at the bottom-right
//! of the library pane (above the playback footer).
//!
//! Sits outside `LibraryView`'s `view_cache`, observes [`TrackSpectrumPreview`],
//! and never occludes pointer events so scrolling and clicking track rows stays
//! completely fluid.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder;
use gpui::{
    App, Bounds, Context, Entity, Font, FontWeight, Hsla, IntoElement, ParentElement, Path, Pixels,
    Point, Render, SharedString, Styled, Subscription, TextRun, Window, canvas, div, fill, point,
    px, size, svg,
};
use gpui_component::{ActiveTheme, h_flex, v_flex};
use spectrum::{TrackSpectrogram, band_position};
use ui_components::cyber;
use ui_resources::i18n::track_spectrum_strings;

use crate::cover_skin::color::{Oklch, to_hsla, to_oklch};
use crate::settings_store::SettingsStore;
use crate::spectrum_view::backdrop::Fade;
use crate::theme_colors::Colors;

use super::{HighlightedTrack, PreviewStatus, TrackSpectrumPreview, UnavailableReason};

pub(crate) const BASE_CARD_WIDTH: f32 = 388.;
pub(crate) const BASE_PLOT_HEIGHT: f32 = 72.;
pub(crate) const CARD_WIDTH: f32 = BASE_CARD_WIDTH * 2.0; // 776px (2x)
pub(crate) const PLOT_HEIGHT: f32 = BASE_PLOT_HEIGHT * 2.0; // 144px (2x)
const MIN_CARD_WIDTH: f32 = 260.;
const MIN_PLOT_HEIGHT: f32 = 72.;
const FREQ_GUTTER: f32 = 32.;
const FADE_DURATION: Duration = Duration::from_millis(160);
const COLOR_BUCKETS: usize = 24;
const MIN_CELL_ENERGY: f32 = 0.025;
const SOLID: (Point<f32>, Point<f32>, Point<f32>) = (point(0., 1.), point(0., 1.), point(0., 1.));

const FREQ_GUIDES: [(f32, &str); 3] = [(100., "100"), (1_000., "1k"), (10_000., "10k")];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DockDimensions {
    pub card_width: f32,
    pub plot_height: f32,
}

/// Computes the 2x spectral dock card width and spectrogram canvas height,
/// clamping cleanly against smaller viewports so it never overflows or covers
/// the window chrome or playback footer.
pub(crate) fn compute_dock_dimensions(viewport_w: f32, viewport_h: f32) -> DockDimensions {
    let max_w = (viewport_w - 48.).max(MIN_CARD_WIDTH);
    let card_width = CARD_WIDTH.min(max_w);
    let avail_plot_h = ((viewport_h - 220.) * 0.42).max(MIN_PLOT_HEIGHT);
    let plot_height = PLOT_HEIGHT.min(avail_plot_h);
    DockDimensions {
        card_width,
        plot_height,
    }
}

pub struct TrackSpectrumDock {
    preview: Entity<TrackSpectrumPreview>,
    host_visible: bool,
    fade: Fade,
    last_track: Option<HighlightedTrack>,
    last_status: PreviewStatus,
    _preview_sub: Subscription,
    _settings_sub: Subscription,
    _appearance_sub: Subscription,
}

impl TrackSpectrumDock {
    pub fn new(preview: Entity<TrackSpectrumPreview>, cx: &mut Context<Self>) -> Self {
        let preview_sub = cx.observe(&preview, |this: &mut Self, preview, cx| {
            this.sync_from_preview(&preview, cx);
        });
        let settings_sub = cx.observe_global::<SettingsStore>(|this: &mut Self, cx| {
            let preview = this.preview.clone();
            this.sync_from_preview(&preview, cx);
        });
        let appearance_sub = cx
            .observe_global::<crate::playlist_appearance::ActivePlaylistAppearance>(
                |this: &mut Self, cx| {
                    let preview = this.preview.clone();
                    this.sync_from_preview(&preview, cx);
                },
            );
        Self {
            preview,
            host_visible: true,
            fade: Fade::new(false, Instant::now(), FADE_DURATION),
            last_track: None,
            last_status: PreviewStatus::Loading,
            _preview_sub: preview_sub,
            _settings_sub: settings_sub,
            _appearance_sub: appearance_sub,
        }
    }

    /// Updated by `MainView` every render (`!cover_mode && settings.track_spectrum_preview()`).
    pub fn set_host_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.host_visible == visible {
            return;
        }
        self.host_visible = visible;
        let preview = self.preview.clone();
        self.sync_from_preview(&preview, cx);
    }

    fn sync_from_preview(
        &mut self,
        preview: &Entity<TrackSpectrumPreview>,
        cx: &mut Context<Self>,
    ) {
        let enabled = crate::playlist_appearance::effective_spectrum(cx).track_spectrum_preview;
        let read = preview.read(cx);
        let active_track = read.current().cloned();
        let active_status = read.status().clone();
        let should_show = self.host_visible && enabled && active_track.is_some();

        if let Some(track) = active_track {
            self.last_track = Some(track);
            self.last_status = active_status;
        }

        self.fade
            .set(should_show, Instant::now(), cx.reduce_motion());
        cx.notify();
    }
}

impl Render for TrackSpectrumDock {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        if self.fade.is_gone(now) {
            return div().absolute().size_0();
        }
        if self.fade.is_moving(now) {
            window.request_animation_frame();
        }
        let Some(track) = self.last_track.clone() else {
            return div().absolute().size_0();
        };

        let opacity = self.fade.level(now);
        let status = self.last_status.clone();
        let strings = track_spectrum_strings();
        let viewport = window.viewport_size();
        let dims = compute_dock_dimensions(f32::from(viewport.width), f32::from(viewport.height));
        let theme = cx.theme();
        let is_dark = theme.mode.is_dark();
        let cyber_chrome = cyber::chrome(cx);
        let fg = Colors::foreground(cx);
        let muted_fg = Colors::muted_foreground(cx);
        let border = Colors::border(cx);
        let bg = Colors::background(cx);
        let popover = Colors::popover(cx);
        let theme_inputs = ThemeSpectrumInputs::from_cx(cx);
        let plot_palette = SpectrogramPalette::from_theme(theme_inputs);
        let accent = plot_palette.accent;
        let card_border = plot_palette.card_border;
        let mono_family = theme.mono_font_family.clone();
        let ui_font = window.text_style().font();
        let mono_font = Font {
            family: mono_family.clone(),
            ..ui_font
        };

        let sample_rate_label = match &status {
            PreviewStatus::Ready { spectrogram, .. } if spectrogram.sample_rate > 0 => {
                Some(fmt_sample_rate(spectrogram.sample_rate))
            }
            _ => None,
        };
        let duration_ms = match &status {
            PreviewStatus::Ready { spectrogram, .. } if spectrogram.duration_ms > 0 => {
                Some(spectrogram.duration_ms)
            }
            _ => track.duration_ms.filter(|&ms| ms > 0).map(|ms| ms as u64),
        };
        let is_cached = matches!(
            status,
            PreviewStatus::Ready {
                from_cache: true,
                ..
            }
        );

        let header = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .items_center()
                    .gap_2()
                    .child(
                        svg()
                            .path("icons/s1-spectrum.svg")
                            .size(px(15.))
                            .flex_shrink_0()
                            .text_color(accent),
                    )
                    .child(
                        div()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(fg)
                            .child(track.title.clone()),
                    )
                    .when(!track.artist.is_empty(), |row| {
                        row.child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(muted_fg.opacity(0.7))
                                .child("·"),
                        )
                        .child(
                            div()
                                .flex_shrink(1.)
                                .min_w(px(0.))
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .text_xs()
                                .text_color(muted_fg)
                                .child(track.artist.clone()),
                        )
                    }),
            )
            .when_some(sample_rate_label, |row, rate| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .font_family(mono_family.clone())
                        .text_size(px(11.))
                        .text_color(muted_fg)
                        .child(rate),
                )
            });

        let plot_well_bg = if is_dark {
            bg.opacity(0.72)
        } else {
            bg.opacity(0.84)
        };
        let plot_status = status.clone();
        let plot_canvas = div()
            .relative()
            .w_full()
            .h(px(dims.plot_height))
            .overflow_hidden()
            .when(cyber_chrome.is_none(), |d| d.rounded(px(7.)))
            .bg(plot_well_bg)
            .border_1()
            .border_color(border.opacity(0.8))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, (), window, cx| {
                        paint_plot(bounds, &plot_status, plot_palette, &mono_font, window, cx);
                    },
                )
                .size_full(),
            )
            .when_some(status_overlay_text(&status, strings), |d, text| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .pl(px(FREQ_GUTTER))
                        .px_3()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .px_2p5()
                                .py(px(3.))
                                .when(cyber_chrome.is_none(), |el| el.rounded(px(5.)))
                                .bg(popover.opacity(0.86))
                                .text_xs()
                                .text_color(muted_fg)
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(text),
                        ),
                )
            });

        let (mid_label, end_label) = match duration_ms {
            Some(ms) if ms > 0 => (fmt_time_ms(ms / 2), fmt_time_ms(ms)),
            _ => (
                SharedString::new_static(""),
                SharedString::new_static("--:--"),
            ),
        };

        let footer = h_flex()
            .w_full()
            .pl(px(FREQ_GUTTER))
            .items_center()
            .justify_between()
            .font_family(mono_family)
            .text_size(px(10.5))
            .text_color(muted_fg.opacity(0.88))
            .child(div().child("0:00"))
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .when(!mid_label.is_empty(), |d| d.child(mid_label))
                    .when(is_cached, |d| {
                        d.child(
                            div()
                                .text_size(px(9.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(accent.opacity(0.9))
                                .child(strings.cached_badge.clone()),
                        )
                    }),
            )
            .child(div().child(end_label));

        let inner = v_flex()
            .relative()
            .w_full()
            .px_3p5()
            .py_2p5()
            .gap_2()
            .child(header)
            .child(plot_canvas)
            .child(footer);

        let card = if let Some(c) = cyber_chrome {
            let surface_bg = c.popover.opacity(if c.is_dark { 0.94 } else { 0.97 });
            div()
                .relative()
                .w(px(dims.card_width))
                .max_w_full()
                .child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, (), window, _| {
                            cyber::paint_chamfer(
                                bounds,
                                cyber::ChamferStyle {
                                    cut_tr: 12.,
                                    cut_bl: 10.,
                                    fill: surface_bg,
                                    border: Some((1., c.border)),
                                },
                                window,
                            );
                            cyber::paint_chamfer_sliver(bounds, 12., 2., 2., c.signal, window);
                            cyber::paint_mini_brackets(
                                bounds, 8., 1.5, c.primary, c.signal, window,
                            );
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
                .child(inner)
        } else {
            div()
                .w(px(dims.card_width))
                .max_w_full()
                .rounded(px(12.))
                .bg(popover.opacity(if is_dark { 0.93 } else { 0.97 }))
                .border_1()
                .border_color(card_border)
                .shadow_lg()
                .child(inner)
        };

        div()
            .absolute()
            .bottom(px(12.))
            .right(px(16.))
            .left(px(16.))
            .flex()
            .justify_end()
            .opacity(opacity)
            .child(card)
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ThemeSpectrumInputs {
    pub primary: Hsla,
    pub secondary_candidates: [Hsla; 3],
    pub peak_accent: Option<Hsla>,
    pub border: Hsla,
    pub foreground: Hsla,
    pub muted_foreground: Hsla,
    pub is_dark: bool,
    pub is_cyber: bool,
}

impl ThemeSpectrumInputs {
    fn from_cx(cx: &App) -> Self {
        let theme = cx.theme();
        let cyber_chrome = cyber::chrome(cx);
        Self {
            primary: cyber_chrome.map_or(theme.primary, |c| c.primary),
            secondary_candidates: match cyber_chrome {
                Some(c) => [c.signal, theme.ring, theme.cyan],
                None => [theme.ring, theme.link, theme.cyan],
            },
            peak_accent: cyber_chrome.map(|c| c.yellow),
            border: theme.border,
            foreground: theme.foreground,
            muted_foreground: theme.muted_foreground,
            is_dark: theme.mode.is_dark(),
            is_cyber: cyber_chrome.is_some(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct SpectrogramPalette {
    pub accent: Hsla,
    pub low: Hsla,
    pub mid: Hsla,
    pub high: Hsla,
    pub card_border: Hsla,
    pub muted: Hsla,
    pub grid: Hsla,
    pub is_dark: bool,
    pub cyber: bool,
}

impl SpectrogramPalette {
    pub(crate) fn from_theme(inputs: ThemeSpectrumInputs) -> Self {
        let p = to_oklch(inputs.primary);
        let grid = lerp_hsla(inputs.border, inputs.foreground, 0.2).opacity(if inputs.is_dark {
            0.22
        } else {
            0.20
        });
        let card_border = lerp_hsla(inputs.border, inputs.primary, 0.28);

        if inputs.is_cyber {
            let signal = inputs.secondary_candidates[0];
            let yellow = inputs.peak_accent.unwrap_or(signal);
            return Self {
                accent: inputs.primary,
                low: inputs.primary,
                mid: signal,
                high: yellow,
                card_border,
                muted: inputs.muted_foreground,
                grid,
                is_dark: inputs.is_dark,
                cyber: true,
            };
        }

        // Pick a harmonious secondary theme accent if one exists (distinct chroma & hue).
        let secondary = inputs
            .secondary_candidates
            .into_iter()
            .find(|&cand| {
                let oc = to_oklch(cand);
                let dh = hue_delta_deg(p.h, oc.h);
                oc.c >= 0.045 && (14.0..=135.0).contains(&dh)
            })
            .map(to_oklch);

        let (low, mid, high) = if inputs.is_dark {
            let low_l = (p.l * 0.56).clamp(0.24, 0.54);
            let low_c = (p.c * 0.82).clamp(0.0, 0.30);
            let mid_l = p.l.clamp(0.52, 0.78);
            let mid_c = (p.c * 1.08).clamp(p.c, 0.33);
            let high_oklch = match secondary {
                Some(sec) => {
                    let blend_h = lerp_hue_deg(p.h, sec.h, 0.55);
                    let blend_c = (p.c.max(sec.c) * 0.85).clamp(0.04, 0.28);
                    let blend_l = (mid_l + 0.22).clamp(0.76, 0.93);
                    Oklch {
                        l: blend_l,
                        c: blend_c,
                        h: blend_h,
                    }
                }
                None => Oklch {
                    l: (mid_l + 0.24).clamp(0.78, 0.94),
                    c: (p.c * 0.68).clamp(0.0, 0.26),
                    h: p.h,
                },
            };
            (
                to_hsla(
                    Oklch {
                        l: low_l,
                        c: low_c,
                        h: p.h,
                    },
                    1.0,
                ),
                to_hsla(
                    Oklch {
                        l: mid_l,
                        c: mid_c,
                        h: p.h,
                    },
                    1.0,
                ),
                to_hsla(high_oklch, 1.0),
            )
        } else {
            let low_l = (p.l * 1.16).clamp(0.56, 0.82);
            let low_c = (p.c * 0.78).clamp(0.0, 0.28);
            let mid_l = p.l.clamp(0.36, 0.62);
            let mid_c = (p.c * 1.10).clamp(p.c, 0.33);
            let high_oklch = match secondary {
                Some(sec) => {
                    let blend_h = lerp_hue_deg(p.h, sec.h, 0.45);
                    let blend_c = (p.c.max(sec.c) * 1.05).clamp(0.04, 0.32);
                    let blend_l = (mid_l * 0.72).clamp(0.24, 0.46);
                    Oklch {
                        l: blend_l,
                        c: blend_c,
                        h: blend_h,
                    }
                }
                None => Oklch {
                    l: (mid_l * 0.70).clamp(0.22, 0.44),
                    c: (p.c * 1.08).clamp(0.0, 0.32),
                    h: p.h,
                },
            };
            (
                to_hsla(
                    Oklch {
                        l: low_l,
                        c: low_c,
                        h: p.h,
                    },
                    1.0,
                ),
                to_hsla(
                    Oklch {
                        l: mid_l,
                        c: mid_c,
                        h: p.h,
                    },
                    1.0,
                ),
                to_hsla(high_oklch, 1.0),
            )
        };

        Self {
            accent: inputs.primary,
            low,
            mid,
            high,
            card_border,
            muted: inputs.muted_foreground,
            grid,
            is_dark: inputs.is_dark,
            cyber: false,
        }
    }
}

fn hue_delta_deg(a: f32, b: f32) -> f32 {
    let d = (b - a).rem_euclid(360.0);
    d.min(360.0 - d)
}

fn lerp_hue_deg(a: f32, b: f32, t: f32) -> f32 {
    let mut dh = b - a;
    if dh > 180.0 {
        dh -= 360.0;
    } else if dh < -180.0 {
        dh += 360.0;
    }
    (a + dh * t.clamp(0.0, 1.0)).rem_euclid(360.0)
}

fn status_overlay_text(
    status: &PreviewStatus,
    strings: &'static ui_resources::i18n::TrackSpectrumStrings,
) -> Option<SharedString> {
    match status {
        PreviewStatus::Loading => Some(strings.analyzing.clone()),
        PreviewStatus::Ready { .. } => None,
        PreviewStatus::Unavailable(UnavailableReason::RemoteUncached) => {
            Some(strings.remote_unavailable.clone())
        }
        PreviewStatus::Unavailable(UnavailableReason::MissingFile) => {
            Some(strings.missing_unavailable.clone())
        }
        PreviewStatus::Unavailable(UnavailableReason::DecodeFailed) => {
            Some(strings.decode_failed.clone())
        }
    }
}

fn paint_plot(
    bounds: Bounds<Pixels>,
    status: &PreviewStatus,
    palette: SpectrogramPalette,
    mono_font: &Font,
    window: &mut Window,
    cx: &mut App,
) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    if w < FREQ_GUTTER + 16. || h < 12. {
        return;
    }

    let origin = bounds.origin;
    let plot_x = FREQ_GUTTER;
    let plot_w = w - FREQ_GUTTER - 4.;
    let plot_y = 3.;
    let plot_h = h - 6.;

    // Subtle vertical divider between frequency labels and plot.
    window.paint_quad(fill(
        Bounds::new(
            point(origin.x + px(plot_x - 2.), origin.y + px(plot_y)),
            size(px(1.), px(plot_h)),
        ),
        palette.grid,
    ));

    // Paint spectrogram heatmap cells when ready.
    if let PreviewStatus::Ready { spectrogram, .. } = status {
        paint_spectrogram_cells(
            origin,
            plot_x,
            plot_y,
            plot_w,
            plot_h,
            spectrogram,
            palette,
            window,
        );
    } else if matches!(status, PreviewStatus::Loading) {
        paint_loading_bars(origin, plot_x, plot_y, plot_w, plot_h, palette, window);
    }

    // Frequency guide hairlines and labels (100 Hz, 1 kHz, 10 kHz).
    for &(hz, label) in &FREQ_GUIDES {
        let norm_y = 1.0 - band_position(hz);
        let y = plot_y + norm_y * plot_h;
        window.paint_quad(fill(
            Bounds::new(
                point(origin.x + px(plot_x), origin.y + px(y.round())),
                size(px(plot_w), px(1.)),
            ),
            palette.grid,
        ));
        let shaped = window.text_system().shape_line(
            SharedString::new_static(label),
            px(10.),
            &[TextRun {
                len: label.len(),
                font: mono_font.clone(),
                color: palette.muted.opacity(0.85),
                background_color: None,
                underline: None,
                strikethrough: None,
            }],
            None,
        );
        let lw = f32::from(shaped.width());
        let tx = (plot_x - 6. - lw).max(2.);
        let ty = (y - 6.5).clamp(1., h - 13.);
        let _ = shaped.paint(
            point(origin.x + px(tx), origin.y + px(ty)),
            px(12.),
            gpui::TextAlign::Left,
            None,
            window,
            cx,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_spectrogram_cells(
    origin: Point<Pixels>,
    plot_x: f32,
    plot_y: f32,
    plot_w: f32,
    plot_h: f32,
    spec: &Arc<TrackSpectrogram>,
    palette: SpectrogramPalette,
    window: &mut Window,
) {
    let slices = usize::from(spec.slices);
    let bands = usize::from(spec.bands);
    if slices == 0 || bands == 0 || !spec.is_valid() {
        return;
    }

    let cell_w = plot_w / slices as f32;
    let cell_h = plot_h / bands as f32;
    let mut buckets: Vec<Option<Path<Pixels>>> = (0..COLOR_BUCKETS).map(|_| None).collect();

    for s in 0..slices {
        let x0 = plot_x + s as f32 * cell_w;
        let x1 = plot_x + (s + 1) as f32 * cell_w;
        // Slight overlap (0.35px) removes subpixel hairline seams between adjacent slices.
        let rx0 = origin.x + px(x0);
        let rx1 = origin.x + px((x1 + 0.35).min(plot_x + plot_w));

        for b in 0..bands {
            let energy = spec.value(s, b);
            if energy < MIN_CELL_ENERGY {
                continue;
            }
            let bucket = ((energy * COLOR_BUCKETS as f32) as usize).min(COLOR_BUCKETS - 1);

            let y_top = plot_y + (bands - 1 - b) as f32 * cell_h;
            let y_bot = y_top + cell_h;
            let ry0 = origin.y + px(y_top);
            let ry1 = origin.y + px((y_bot + 0.35).min(plot_y + plot_h));

            push_quad(&mut buckets[bucket], rx0, ry0, rx1, ry1);
        }
    }

    for (idx, path) in buckets.into_iter().enumerate() {
        let Some(path) = path else {
            continue;
        };
        let color = bucket_color(idx, palette);
        window.paint_path(path, color);
    }
}

fn paint_loading_bars(
    origin: Point<Pixels>,
    plot_x: f32,
    plot_y: f32,
    plot_w: f32,
    plot_h: f32,
    palette: SpectrogramPalette,
    window: &mut Window,
) {
    // Calm silhouette of soft placeholder bars so the loading state looks alive without flicker.
    const BARS: usize = 32;
    let step = plot_w / BARS as f32;
    let bar_w = (step * 0.55).max(2.);
    let mut path: Option<Path<Pixels>> = None;
    for i in 0..BARS {
        let t = i as f32 / (BARS - 1) as f32;
        let wave = 0.22
            + 0.36 * (t * std::f32::consts::PI).sin()
            + 0.14 * (t * 5.0 * std::f32::consts::PI).sin().abs();
        let h = plot_h * wave;
        let x0 = origin.x + px(plot_x + i as f32 * step + (step - bar_w) * 0.5);
        let y0 = origin.y + px(plot_y + plot_h - h);
        let x1 = x0 + px(bar_w);
        let y1 = origin.y + px(plot_y + plot_h);
        push_quad(&mut path, x0, y0, x1, y1);
    }
    if let Some(path) = path {
        window.paint_path(path, palette.accent.opacity(0.14));
    }
}

fn push_quad(slot: &mut Option<Path<Pixels>>, x0: Pixels, y0: Pixels, x1: Pixels, y1: Pixels) {
    let a = point(x0, y0);
    let b = point(x1, y0);
    let c = point(x1, y1);
    let d = point(x0, y1);
    let path = slot.get_or_insert_with(|| Path::new(a));
    path.push_triangle((a, b, c), SOLID);
    path.push_triangle((a, c, d), SOLID);
}

pub(crate) fn bucket_color(bucket: usize, palette: SpectrogramPalette) -> Hsla {
    let t = (bucket as f32 + 0.5) / COLOR_BUCKETS as f32;
    let curved = t.powf(0.85);

    let split = if palette.cyber { 0.6 } else { 0.55 };
    let base = if t < split {
        lerp_hsla(palette.low, palette.mid, t / split)
    } else {
        lerp_hsla(palette.mid, palette.high, (t - split) / (1.0 - split))
    };
    let alpha = if palette.is_dark {
        (0.18 + 0.80 * curved).clamp(0.15, 0.98)
    } else {
        (0.20 + 0.78 * curved).clamp(0.16, 0.96)
    };
    base.opacity(alpha)
}

fn lerp_hsla(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let t = t.clamp(0.0, 1.0);
    let oa = to_oklch(a);
    let ob = to_oklch(b);
    let mut dh = ob.h - oa.h;
    if dh > 180.0 {
        dh -= 360.0;
    } else if dh < -180.0 {
        dh += 360.0;
    }
    let h = (oa.h + dh * t).rem_euclid(360.0);
    let l = oa.l + (ob.l - oa.l) * t;
    let c = oa.c + (ob.c - oa.c) * t;
    to_hsla(Oklch { l, c, h }, 1.0)
}

pub(crate) fn fmt_sample_rate(sample_rate: u32) -> SharedString {
    if sample_rate >= 1_000 {
        let khz = sample_rate as f32 / 1_000.0;
        if (khz - khz.round()).abs() < 0.05 {
            format!("{:.0} kHz", khz).into()
        } else {
            format!("{:.1} kHz", khz).into()
        }
    } else {
        format!("{sample_rate} Hz").into()
    }
}

pub(crate) fn fmt_time_ms(ms: u64) -> SharedString {
    let total_secs = ms / 1_000;
    let hours = total_secs / 3_600;
    let mins = (total_secs / 60) % 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}").into()
    } else {
        format!("{mins}:{secs:02}").into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_sample_rates_and_times_cleanly() {
        assert_eq!(fmt_sample_rate(44_100).as_ref(), "44.1 kHz");
        assert_eq!(fmt_sample_rate(48_000).as_ref(), "48 kHz");
        assert_eq!(fmt_sample_rate(96_000).as_ref(), "96 kHz");
        assert_eq!(fmt_sample_rate(800).as_ref(), "800 Hz");

        assert_eq!(fmt_time_ms(0).as_ref(), "0:00");
        assert_eq!(fmt_time_ms(65_000).as_ref(), "1:05");
        assert_eq!(fmt_time_ms(3_661_000).as_ref(), "1:01:01");
    }

    #[test]
    fn dock_dimensions_scale_to_2x_and_clamp_on_small_viewports() {
        let wide = compute_dock_dimensions(1400., 900.);
        assert_eq!(wide.card_width, BASE_CARD_WIDTH * 2.0);
        assert_eq!(wide.plot_height, BASE_PLOT_HEIGHT * 2.0);

        let narrow = compute_dock_dimensions(520., 460.);
        assert!(narrow.card_width <= 520. - 48.);
        assert!(narrow.card_width >= MIN_CARD_WIDTH);
        assert!(narrow.plot_height < PLOT_HEIGHT);
        assert!(narrow.plot_height >= MIN_PLOT_HEIGHT);

        let tiny = compute_dock_dimensions(200., 200.);
        assert_eq!(tiny.card_width, MIN_CARD_WIDTH);
        assert_eq!(tiny.plot_height, MIN_PLOT_HEIGHT);
    }

    #[test]
    fn theme_palette_tracks_equipped_theme_across_dark_light_and_cyber() {
        let matrix = SpectrogramPalette::from_theme(ThemeSpectrumInputs {
            primary: gpui::rgb(0x00ff00).into(),
            secondary_candidates: [
                gpui::rgb(0x00ff00).into(),
                gpui::rgb(0x00ff00).into(),
                gpui::rgb(0x00ffd5).into(),
            ],
            peak_accent: None,
            border: gpui::rgb(0x0d3a0d).into(),
            foreground: gpui::rgb(0x88ff88).into(),
            muted_foreground: gpui::rgb(0x44aa44).into(),
            is_dark: true,
            is_cyber: false,
        });
        let catppuccin_mocha = SpectrogramPalette::from_theme(ThemeSpectrumInputs {
            primary: gpui::rgb(0x89b4fa).into(),
            secondary_candidates: [
                gpui::rgb(0xcba6f7).into(),
                gpui::rgb(0x89b4fa).into(),
                gpui::rgb(0x94e2d5).into(),
            ],
            peak_accent: None,
            border: gpui::rgb(0x313244).into(),
            foreground: gpui::rgb(0xcdd6f4).into(),
            muted_foreground: gpui::rgb(0xa6adc8).into(),
            is_dark: true,
            is_cyber: false,
        });
        let solarized_light = SpectrogramPalette::from_theme(ThemeSpectrumInputs {
            primary: gpui::rgb(0x586e75).into(),
            secondary_candidates: [
                gpui::rgb(0x587573).into(),
                gpui::rgb(0x586e75).into(),
                gpui::rgb(0x587573).into(),
            ],
            peak_accent: None,
            border: gpui::rgb(0xd3cbb7).into(),
            foreground: gpui::rgb(0x586e75).into(),
            muted_foreground: gpui::rgb(0x93a1a1).into(),
            is_dark: false,
            is_cyber: false,
        });
        let cyber = SpectrogramPalette::from_theme(ThemeSpectrumInputs {
            primary: gpui::rgb(0xff5e5b).into(),
            secondary_candidates: [
                gpui::rgb(0x00e8f2).into(),
                gpui::rgb(0x00e8f2).into(),
                gpui::rgb(0x00e8f2).into(),
            ],
            peak_accent: Some(gpui::rgb(0xfcee0a).into()),
            border: gpui::rgb(0x452430).into(),
            foreground: gpui::rgb(0xf5ece8).into(),
            muted_foreground: gpui::rgb(0xb99ba6).into(),
            is_dark: true,
            is_cyber: true,
        });

        // Distinct themes yield distinct mid-bucket spectrogram colors.
        let m_mid = bucket_color(COLOR_BUCKETS / 2, matrix);
        let c_mid = bucket_color(COLOR_BUCKETS / 2, catppuccin_mocha);
        let s_mid = bucket_color(COLOR_BUCKETS / 2, solarized_light);
        let y_mid = bucket_color(COLOR_BUCKETS / 2, cyber);
        assert!(Colors::distance(m_mid, c_mid) > 0.3);
        assert!(Colors::distance(c_mid, y_mid) > 0.3);
        assert!(Colors::distance(m_mid, s_mid) > 0.3);

        // Dark themes ramp brighter at peak energy; light themes ramp deeper for contrast.
        let dark_low_l = to_oklch(bucket_color(0, catppuccin_mocha)).l;
        let dark_high_l = to_oklch(bucket_color(COLOR_BUCKETS - 1, catppuccin_mocha)).l;
        assert!(dark_high_l > dark_low_l);

        let light_low_l = to_oklch(bucket_color(0, solarized_light)).l;
        let light_high_l = to_oklch(bucket_color(COLOR_BUCKETS - 1, solarized_light)).l;
        assert!(light_high_l < light_low_l);
    }
}
