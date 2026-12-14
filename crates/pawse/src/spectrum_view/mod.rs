mod paint;
pub mod quick_menu;
pub mod settings;

use std::sync::Arc;
use std::time::{Duration, Instant};

use audio_output::SignalTap;
use gpui::{
    App, AppContext, Bounds, Context, DispatchPhase, Font, InteractiveElement, IntoElement,
    MouseExitEvent, MouseMoveEvent, ParentElement, Pixels, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Task, Window, canvas, div,
};
use gpui_component::ActiveTheme;
use spectrum::{Analyzer, Settings, ZONES};
use ui_components::cyber;

use crate::frame_grid;
use crate::services::Services;
use crate::settings_store::{
    SettingsStore, SpectrumColor, SpectrumFrameRate, SpectrumGain, SpectrumStyle,
};
use crate::theme_colors::Colors;
use paint::{Frame, Palette};

pub const WIDE_MAX_WIDTH: f32 = 1_200.;
pub const COVER_FRACTION: f32 = 0.3;

const IDLE_POLL: Duration = Duration::from_millis(250);
const LATENCY_REFRESH: Duration = Duration::from_secs(3);
const ZONE_TEXT_REFRESH: Duration = Duration::from_millis(125);
const HIDDEN_AFTER: Duration = Duration::from_secs(1);
const DEFAULT_POINTS: usize = 256;
const MAX_POINTS: usize = 1_024;

pub struct Block {
    pub gap: f32,
    min: f32,
    share: f32,
    max: f32,
}

impl Block {
    pub fn fit(&self, stack: f32, keep: f32) -> Option<f32> {
        let height = (stack * self.share)
            .clamp(self.min, self.max)
            .min(stack - keep - self.gap);
        (height >= self.min).then_some(height)
    }
}

pub enum Placement {
    Overlay,
    Below(Block),
    Strip(Block),
}

/// Resolve the active spectrum style for rendering and layout. When
/// `Braindance` is saved and the user switches away from a Cyberpunk 2077
/// theme, render `Monstercat` without overwriting the saved preference.
pub fn effective_style(style: SpectrumStyle, cx: &App) -> SpectrumStyle {
    if style == SpectrumStyle::Braindance && !cyber::is_active(cx) {
        SpectrumStyle::Monstercat
    } else {
        style
    }
}

pub fn placement(style: SpectrumStyle) -> Placement {
    match style {
        SpectrumStyle::Cover => Placement::Overlay,
        SpectrumStyle::Silhouette => Placement::Strip(Block {
            gap: 0.,
            min: 40.,
            share: 0.09,
            max: 112.,
        }),
        SpectrumStyle::Zones => Placement::Below(Block {
            gap: 22.,
            min: 110.,
            share: 0.22,
            max: 260.,
        }),
        SpectrumStyle::Analyzer => Placement::Below(Block {
            gap: 26.,
            min: 210.,
            share: 0.38,
            max: 420.,
        }),
        SpectrumStyle::Monstercat => Placement::Below(Block {
            gap: 22.,
            min: 110.,
            share: 0.26,
            max: 300.,
        }),
        SpectrumStyle::SoundCloud => Placement::Below(Block {
            gap: 20.,
            min: 90.,
            share: 0.2,
            max: 220.,
        }),
        SpectrumStyle::Gutter => Placement::Below(Block {
            gap: 16.,
            min: 200.,
            share: 0.42,
            max: 460.,
        }),
        SpectrumStyle::Braindance => Placement::Below(Block {
            gap: 16.,
            min: 76.,
            share: 0.22,
            max: 220.,
        }),
    }
}

fn release_seconds(style: SpectrumStyle) -> f32 {
    match style {
        SpectrumStyle::Cover => 0.34,
        SpectrumStyle::Silhouette => 0.3,
        SpectrumStyle::Zones => 0.22,
        SpectrumStyle::Analyzer => 0.16,
        SpectrumStyle::Monstercat => 0.2,
        SpectrumStyle::SoundCloud => 0.18,
        SpectrumStyle::Gutter => 0.14,
        SpectrumStyle::Braindance => 0.18,
    }
}

pub struct SpectrumView {
    analyzer: Analyzer,
    style: SpectrumStyle,
    color: SpectrumColor,
    gain: SpectrumGain,
    settings: Settings,
    period: Duration,
    window_active: bool,
    rate: u32,
    legend: SharedString,
    tap: Option<Arc<SignalTap>>,
    wanted: bool,
    cover_luma: f32,
    bounds: Bounds<Pixels>,
    hover: Option<f32>,
    readout: Option<(usize, SharedString)>,
    readout_at: Instant,
    zone_text: [SharedString; ZONES.len()],
    zone_text_at: Instant,
    sweep_epoch: Instant,
    last_tick: Instant,
    painted_at: Instant,
    idle: bool,
    latency_at: Option<Instant>,
    frames: Option<Task<()>>,
    _settings_subscription: Subscription,
}

impl SpectrumView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let settings_subscription =
            cx.observe_global::<SettingsStore>(|this: &mut Self, cx| this.apply_settings(cx));
        let mut view = Self {
            analyzer: Analyzer::new(),
            style: SpectrumStyle::default(),
            color: SpectrumColor::default(),
            gain: SpectrumGain::default(),
            settings: Settings::default(),
            period: frame_grid::FAST,
            window_active: true,
            rate: 0,
            legend: SharedString::default(),
            tap: None,
            wanted: false,
            cover_luma: 1.,
            bounds: Bounds::default(),
            hover: None,
            readout: None,
            readout_at: Instant::now(),
            zone_text: std::array::from_fn(|_| SharedString::new_static("—")),
            zone_text_at: Instant::now(),
            sweep_epoch: Instant::now(),
            last_tick: Instant::now(),
            painted_at: Instant::now(),
            idle: false,
            latency_at: None,
            frames: None,
            _settings_subscription: settings_subscription,
        };
        view.analyzer.set_points(DEFAULT_POINTS);
        view.apply_settings(cx);
        view
    }

    pub fn set_cover_luma(&mut self, luma: f32) {
        self.cover_luma = luma;
    }

    fn clear_hover(&mut self, cx: &mut Context<Self>) {
        if self.hover.take().is_some() {
            self.readout = None;
            cx.notify();
        }
    }

    pub fn set_wanted(&mut self, wanted: bool, cx: &mut Context<Self>) {
        if self.wanted == wanted {
            return;
        }
        self.wanted = wanted;
        if wanted {
            self.last_tick = Instant::now();
            self.painted_at = self.last_tick;
            self.idle = false;
            self.frames = Some(cx.spawn(async move |this, cx| {
                loop {
                    let Ok(wait) = this.update(cx, |view, cx| view.tick(cx)) else {
                        return;
                    };
                    cx.background_executor().timer(wait).await;
                }
            }));
        } else {
            self.frames = None;
            if let Some(tap) = self.tap.take() {
                tap.set_active(false);
            }
            self.analyzer.reset();
            self.hover = None;
            self.readout = None;
        }
    }

    fn refresh_readout(&mut self, style: SpectrumStyle, now: Instant) {
        let index = self
            .hover
            .filter(|_| paint::shows_readout(style))
            .and_then(|x| {
                paint::hover_index(
                    style,
                    f32::from(self.bounds.size.width),
                    f32::from(self.bounds.size.height),
                    x,
                    &self.analyzer,
                )
            });
        let Some(index) = index else {
            self.readout = None;
            return;
        };
        let same = self.readout.as_ref().is_some_and(|(i, _)| *i == index);
        if same && now.duration_since(self.readout_at) < ZONE_TEXT_REFRESH {
            return;
        }
        self.readout_at = now;
        let hz = self.analyzer.frequencies()[index];
        let db = self.analyzer.levels()[index];
        self.readout = Some((index, paint::readout_text(style, hz, db)));
    }

    fn apply_settings(&mut self, cx: &mut Context<Self>) {
        let store = cx.global::<SettingsStore>();
        let style = store.spectrum_style();
        let active_style = effective_style(style, cx);
        let settings = Settings {
            smoothing_octaves: store.spectrum_smoothing().octaves(active_style),
            tilt_db_per_octave: store.spectrum_tilt().db_per_octave(),
            release_seconds: release_seconds(active_style),
        };
        self.period = match store.spectrum_frame_rate() {
            SpectrumFrameRate::HighRefresh => frame_grid::FASTEST,
            SpectrumFrameRate::Smooth => frame_grid::FAST,
            SpectrumFrameRate::Efficient => frame_grid::SLOW,
        };
        let (color, gain) = (store.spectrum_color(), store.spectrum_gain());
        if (color, gain) != (self.color, self.gain) {
            self.color = color;
            self.gain = gain;
            cx.notify();
        }
        if style == self.style && settings == self.settings && !self.legend.is_empty() {
            return;
        }
        self.style = style;
        self.settings = settings;
        self.analyzer.set_settings(settings);
        self.refresh_legend();
        cx.notify();
    }

    fn refresh_legend(&mut self) {
        let fft = spectrum::window_len(if self.rate > 0 { self.rate } else { 44_100 });
        let fraction = (1. / self.settings.smoothing_octaves).round() as u32;
        let tilt = self.settings.tilt_db_per_octave;
        let tilt = if tilt > 0. {
            format!("tilt +{tilt} dB/oct")
        } else {
            "tilt off".to_string()
        };
        self.legend = format!("FFT {fft} · 1/{fraction} oct · {tilt} · zones dBFS RMS").into();
    }

    fn sync_tap(&mut self, cx: &mut Context<Self>) {
        let tap = cx.global::<Services>().player.signal_tap();
        let same = match (&tap, &self.tap) {
            (Some(new), Some(old)) => Arc::ptr_eq(new, old),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        if let Some(old) = self.tap.take() {
            old.set_active(false);
        }
        if let Some(new) = &tap {
            new.set_active(true);
        }
        self.tap = tap;
        self.latency_at = None;
    }

    fn refresh_latency(&mut self, cx: &mut Context<Self>) {
        let Some(tap) = &self.tap else {
            return;
        };
        if self
            .latency_at
            .is_some_and(|at| at.elapsed() < LATENCY_REFRESH)
        {
            return;
        }
        let output = cx.global::<Services>().output.clone();
        if !Arc::ptr_eq(tap, &output.signal_tap()) {
            return;
        }
        self.latency_at = Some(Instant::now());
        cx.background_spawn(async move { output.refresh_tap_latency() })
            .detach();
    }

    fn tick(&mut self, cx: &mut Context<Self>) -> Duration {
        self.sync_tap(cx);
        let style = effective_style(self.style, cx);
        let width = paint::plot_width(style, f32::from(self.bounds.size.width));
        if width > 1. {
            let count = (width / paint::point_step(style, width)) as usize + 1;
            self.analyzer.set_points(count.clamp(2, MAX_POINTS));
        }
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f32();
        self.last_tick = now;
        let rate = self.tap.as_ref().and_then(|tap| {
            let rate = tap.sample_rate();
            tap.read(self.analyzer.signal_tail_mut(rate))
        });
        if rate.is_none() && self.analyzer.is_settled(paint::uses_peaks(style)) {
            self.idle = true;
            return IDLE_POLL;
        }
        if std::mem::take(&mut self.idle) {
            self.painted_at = now;
        }
        if now.duration_since(self.painted_at) > HIDDEN_AFTER {
            cx.notify();
            return IDLE_POLL;
        }
        if rate.is_some() {
            self.refresh_latency(cx);
        }
        if let Some(rate) = rate
            && rate != self.rate
        {
            self.rate = rate;
            self.refresh_legend();
        }
        self.analyzer.update(rate, dt);
        if style == SpectrumStyle::Analyzer
            && now.duration_since(self.zone_text_at) >= ZONE_TEXT_REFRESH
        {
            self.zone_text_at = now;
            for (z, text) in self.zone_text.iter_mut().enumerate() {
                let level = self.analyzer.zone_level(z);
                *text = if level < -90. {
                    SharedString::new_static("—")
                } else {
                    paint::db_value(level).into()
                };
            }
        }
        self.refresh_readout(style, now);
        cx.notify();
        let period = if cx.reduce_motion() {
            frame_grid::SLOWEST
        } else if self.window_active {
            self.period
        } else {
            self.period.max(frame_grid::FAST)
        };
        frame_grid::wait(period, Duration::ZERO)
    }
}

impl Drop for SpectrumView {
    fn drop(&mut self) {
        if let Some(tap) = self.tap.take() {
            tap.set_active(false);
        }
    }
}

impl Render for SpectrumView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.window_active = window.is_window_active();
        if !cfg!(target_os = "macos") && !window.is_window_hovered() && self.hover.take().is_some()
        {
            self.readout = None;
        }
        let style = effective_style(self.style, cx);
        let store = cx.global::<SettingsStore>();
        let expected_settings = Settings {
            smoothing_octaves: store.spectrum_smoothing().octaves(style),
            tilt_db_per_octave: store.spectrum_tilt().db_per_octave(),
            release_seconds: release_seconds(style),
        };
        if expected_settings != self.settings {
            self.settings = expected_settings;
            self.analyzer.set_settings(expected_settings);
            self.refresh_legend();
        }
        let reduce_motion = cx.reduce_motion();
        let accent = match self.color {
            SpectrumColor::Rainbow => paint::hue(0.15, 1.),
            other => other
                .rgb()
                .map_or_else(|| Colors::primary(cx), |c| gpui::rgb(c).into()),
        };
        let cyber_chrome = cyber::chrome(cx);
        let is_dark = cx.theme().mode.is_dark();
        let palette = Palette {
            accent,
            fg: Colors::foreground(cx),
            muted: Colors::muted_foreground(cx),
            signal: cyber_chrome.map_or(accent, |c| c.signal),
            yellow: cyber_chrome.map_or(accent, |c| c.yellow),
            yellow_ink: cyber_chrome.map_or(Colors::background(cx), |c| c.yellow_ink),
            is_dark,
            rainbow: self.color == SpectrumColor::Rainbow,
            themed: self.color == SpectrumColor::Theme,
        };
        let sweep_phase = (self.sweep_epoch.elapsed().as_secs_f32() / 2.6).fract();
        let gain_db = self.gain.db();
        let ui_font = window.text_style().font();
        let mono_font = Font {
            family: cx.theme().mono_font_family.clone(),
            ..ui_font.clone()
        };
        let name_font = paint::semibold(&ui_font);
        let measure = cx.entity();
        let entity = cx.entity();
        let left = cx.entity();
        div()
            .id("spectrum")
            .size_full()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !*hovered {
                    this.clear_hover(cx);
                }
            }))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                this.hover = Some(f32::from(event.position.x - this.bounds.origin.x));
                let active_style = effective_style(this.style, cx);
                this.refresh_readout(active_style, Instant::now());
                cx.notify();
            }))
            .child(
                canvas(
                    move |bounds, _, cx| {
                        measure.update(cx, |this, _| {
                            this.bounds = bounds;
                            this.painted_at = Instant::now();
                        });
                    },
                    move |bounds, (), window, cx| {
                        window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture {
                                left.update(cx, |this, cx| this.clear_hover(cx));
                            }
                        });
                        entity.update(cx, |this, cx| {
                            let frame = Frame {
                                analyzer: &this.analyzer,
                                gain_db,
                                style,
                                palette,
                                cover_luma: this.cover_luma,
                                hovered: this.hover.is_some(),
                                reduce_motion,
                                sweep_phase,
                                readout: this.readout.as_ref().map(|(i, text)| (*i, text)),
                                zone_text: &this.zone_text,
                                legend: &this.legend,
                                ui_font: &ui_font,
                                name_font: &name_font,
                                mono_font: &mono_font,
                            };
                            paint::draw(&frame, bounds, window, cx);
                        });
                    },
                )
                .size_full(),
            )
    }
}
