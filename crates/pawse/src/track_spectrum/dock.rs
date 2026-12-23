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

use crate::cover_skin::color::{oklch, to_hsla, to_oklch};
use crate::settings_store::{SettingsStore, SpectrumColor};
use crate::spectrum_view::backdrop::Fade;
use crate::spectrum_view::paint::hue;
use crate::theme_colors::Colors;

use super::{HighlightedTrack, PreviewStatus, TrackSpectrumPreview, UnavailableReason};

const CARD_WIDTH: f32 = 388.;
const PLOT_HEIGHT: f32 = 72.;
const FREQ_GUTTER: f32 = 26.;
const FADE_DURATION: Duration = Duration::from_millis(160);
const COLOR_BUCKETS: usize = 20;
const MIN_CELL_ENERGY: f32 = 0.025;
const SOLID: (Point<f32>, Point<f32>, Point<f32>) = (point(0., 1.), point(0., 1.), point(0., 1.));

const FREQ_GUIDES: [(f32, &str); 3] = [(100., "100"), (1_000., "1k"), (10_000., "10k")];

pub struct TrackSpectrumDock {
    preview: Entity<TrackSpectrumPreview>,
    host_visible: bool,
    fade: Fade,
    last_track: Option<HighlightedTrack>,
    last_status: PreviewStatus,
    _preview_sub: Subscription,
    _settings_sub: Subscription,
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
        Self {
            preview,
            host_visible: true,
            fade: Fade::new(false, Instant::now(), FADE_DURATION),
            last_track: None,
            last_status: PreviewStatus::Loading,
            _preview_sub: preview_sub,
            _settings_sub: settings_sub,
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
        let enabled = cx.global::<SettingsStore>().track_spectrum_preview();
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
        let color_pref = cx.global::<SettingsStore>().spectrum_color();
        let is_dark = cx.theme().mode.is_dark();
        let cyber_chrome = cyber::chrome(cx);
        let fg = Colors::foreground(cx);
        let muted_fg = Colors::muted_foreground(cx);
        let border = Colors::border(cx);
        let bg = Colors::background(cx);
        let popover = Colors::popover(cx);
        let accent = resolve_accent(color_pref, cx);
        let mono_family = cx.theme().mono_font_family.clone();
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

        let plot_palette = SpectrogramPalette {
            accent,
            signal: cyber_chrome.map_or(accent, |c| c.signal),
            yellow: cyber_chrome.map_or(accent, |c| c.yellow),
            muted: muted_fg,
            grid: if is_dark {
                fg.opacity(0.11)
            } else {
                fg.opacity(0.13)
            },
            is_dark,
            rainbow: color_pref == SpectrumColor::Rainbow,
            cyber: cyber_chrome.is_some(),
        };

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
                    .gap_1p5()
                    .child(
                        svg()
                            .path("icons/s1-spectrum.svg")
                            .size(px(13.))
                            .flex_shrink_0()
                            .text_color(accent),
                    )
                    .child(
                        div()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_xs()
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
                        .text_size(px(10.))
                        .text_color(muted_fg)
                        .child(rate),
                )
            });

        let plot_well_bg = if is_dark {
            bg.opacity(0.68)
        } else {
            bg.opacity(0.76)
        };
        let plot_status = status.clone();
        let plot_canvas = div()
            .relative()
            .w_full()
            .h(px(PLOT_HEIGHT))
            .overflow_hidden()
            .when(cyber_chrome.is_none(), |d| d.rounded(px(6.)))
            .bg(plot_well_bg)
            .border_1()
            .border_color(border.opacity(0.75))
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
                        .px_2()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .px_2()
                                .py(px(2.))
                                .when(cyber_chrome.is_none(), |el| el.rounded(px(4.)))
                                .bg(popover.opacity(0.8))
                                .text_size(px(10.5))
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
            .text_size(px(9.5))
            .text_color(muted_fg.opacity(0.85))
            .child(div().child("0:00"))
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .when(!mid_label.is_empty(), |d| d.child(mid_label))
                    .when(is_cached, |d| {
                        d.child(
                            div()
                                .text_size(px(8.5))
                                .text_color(accent.opacity(0.85))
                                .child(strings.cached_badge.clone()),
                        )
                    }),
            )
            .child(div().child(end_label));

        let inner = v_flex()
            .relative()
            .w_full()
            .px_3()
            .py_2()
            .gap_1p5()
            .child(header)
            .child(plot_canvas)
            .child(footer);

        let card = if let Some(c) = cyber_chrome {
            let surface_bg = c.popover.opacity(if c.is_dark { 0.94 } else { 0.97 });
            div()
                .relative()
                .w(px(CARD_WIDTH))
                .max_w_full()
                .child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, (), window, _| {
                            cyber::paint_chamfer(
                                bounds,
                                cyber::ChamferStyle {
                                    cut_tr: 10.,
                                    cut_bl: 8.,
                                    fill: surface_bg,
                                    border: Some((1., c.border)),
                                },
                                window,
                            );
                            cyber::paint_chamfer_sliver(bounds, 10., 2., 2., c.signal, window);
                            cyber::paint_mini_brackets(
                                bounds, 7., 1.5, c.primary, c.signal, window,
                            );
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
                .child(inner)
        } else {
            div()
                .w(px(CARD_WIDTH))
                .max_w_full()
                .rounded(px(10.))
                .bg(popover.opacity(if is_dark { 0.92 } else { 0.96 }))
                .border_1()
                .border_color(border)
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

#[derive(Clone, Copy)]
struct SpectrogramPalette {
    accent: Hsla,
    signal: Hsla,
    yellow: Hsla,
    muted: Hsla,
    grid: Hsla,
    is_dark: bool,
    rainbow: bool,
    cyber: bool,
}

fn resolve_accent(color: SpectrumColor, cx: &App) -> Hsla {
    match color {
        SpectrumColor::Rainbow => hue(0.15, 1.),
        other => other
            .rgb()
            .map_or_else(|| Colors::primary(cx), |rgb| gpui::rgb(rgb).into()),
    }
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
            px(8.5),
            &[TextRun {
                len: label.len(),
                font: mono_font.clone(),
                color: palette.muted.opacity(0.8),
                background_color: None,
                underline: None,
                strikethrough: None,
            }],
            None,
        );
        let lw = f32::from(shaped.width());
        let tx = (plot_x - 5. - lw).max(2.);
        let ty = (y - 5.5).clamp(1., h - 11.);
        let _ = shaped.paint(
            point(origin.x + px(tx), origin.y + px(ty)),
            px(10.),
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
            let bucket = if palette.rainbow {
                // In rainbow mode, quantize by band frequency so lows->highs sweep hue cleanly.
                let band_t = b as f32 / bands.saturating_sub(1).max(1) as f32;
                // Modulate with two intensity tiers via upper/lower half of bucket table.
                let hue_buckets = COLOR_BUCKETS / 2;
                let hb = ((band_t * hue_buckets as f32) as usize).min(hue_buckets - 1);
                if energy > 0.55 { hue_buckets + hb } else { hb }
            } else {
                ((energy * COLOR_BUCKETS as f32) as usize).min(COLOR_BUCKETS - 1)
            };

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

fn bucket_color(bucket: usize, palette: SpectrogramPalette) -> Hsla {
    if palette.rainbow {
        let half = COLOR_BUCKETS / 2;
        let loud = bucket >= half;
        let hb = bucket % half;
        let t = (hb as f32 + 0.5) / half as f32;
        let alpha = if loud { 0.94 } else { 0.44 };
        return hue(t, alpha);
    }

    let t = (bucket as f32 + 0.5) / COLOR_BUCKETS as f32;
    let curved = t.powf(0.85);

    if palette.cyber {
        // Cyberpunk ramp: primary -> HUD signal cyan/crimson -> peak yellow.
        let base = if t < 0.6 {
            lerp_hsla(palette.accent, palette.signal, t / 0.6)
        } else {
            lerp_hsla(palette.signal, palette.yellow, (t - 0.6) / 0.4)
        };
        return base.opacity((0.18 + 0.80 * curved).clamp(0.15, 0.98));
    }

    let base_oklch = to_oklch(palette.accent);
    let (l, c, alpha) = if palette.is_dark {
        // Dark themes: deep translucent base -> vibrant accent -> luminous crest.
        let l = (base_oklch.l * (0.55 + 0.55 * curved) + 0.22 * t.powf(2.4)).clamp(0.22, 0.94);
        let c = (base_oklch.c * (0.75 + 0.35 * (1.0 - t * 0.45))).clamp(0.0, 0.34);
        let a = (0.16 + 0.82 * curved).clamp(0.14, 0.98);
        (l, c, a)
    } else {
        // Light themes: soft tint -> rich saturated accent -> deep high-contrast peak.
        let l = (base_oklch.l * (1.12 - 0.42 * curved)).clamp(0.24, 0.82);
        let c = (base_oklch.c * (0.75 + 0.35 * curved)).clamp(0.0, 0.34);
        let a = (0.18 + 0.78 * curved).clamp(0.16, 0.96);
        (l, c, a)
    };
    to_hsla(oklch(l, c, base_oklch.h), alpha)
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
    to_hsla(oklch(l, c, h), 1.0)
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
}
