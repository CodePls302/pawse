pub mod backdrop;
pub mod mini;
mod paint;
pub mod quick_menu;
pub mod settings;

use std::sync::Arc;
use std::time::{Duration, Instant};

use audio_output::SignalTap;
use gpui::{
    App, AppContext, Bounds, Context, DispatchPhase, Entity, EntityId, Font, Global,
    InteractiveElement, IntoElement, MouseExitEvent, MouseMoveEvent, ParentElement, Pixels, Render,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Task, WeakEntity, Window,
    canvas, div,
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
/// Points the analyzer keeps when only the backdrop reads it: it folds them
/// into a few dozen soft bars, so more would only cost.
const BACKDROP_POINTS: usize = 128;

/// The window's one spectrum feed, for views outside Cover view (the backdrop,
/// the mini spectrum in the playlist header). It is the cover view's
/// `SpectrumView`; held weakly so a closed window takes it along.
struct Shared(WeakEntity<SpectrumView>);

impl Global for Shared {}

/// The spectrum feed of the newest main window, if it is still alive.
pub fn shared(cx: &App) -> Option<Entity<SpectrumView>> {
    cx.try_global::<Shared>()
        .and_then(|shared| shared.0.upgrade())
}

/// The analyzer's point count for a plot of `width` px drawn in `style`.
fn points_for(style: SpectrumStyle, width: f32) -> Option<usize> {
    let width = paint::plot_width(style, width);
    (width > 1.)
        .then(|| ((width / paint::point_step(style, width)) as usize + 1).clamp(2, MAX_POINTS))
}

/// The resolved colours a style paints with (`Palette`), from the colour
/// setting and the theme.
fn palette(color: SpectrumColor, cx: &App) -> Palette {
    let accent = match color {
        SpectrumColor::Rainbow => paint::hue(0.15, 1.),
        other => other
            .rgb()
            .map_or_else(|| Colors::primary(cx), |c| gpui::rgb(c).into()),
    };
    let cyber_chrome = cyber::chrome(cx);
    Palette {
        accent,
        fg: Colors::foreground(cx),
        muted: Colors::muted_foreground(cx),
        signal: cyber_chrome.map_or(accent, |c| c.signal),
        yellow: cyber_chrome.map_or(accent, |c| c.yellow),
        yellow_ink: cyber_chrome.map_or(Colors::background(cx), |c| c.yellow_ink),
        is_dark: cx.theme().mode.is_dark(),
        rainbow: color == SpectrumColor::Rainbow,
        themed: color == SpectrumColor::Theme,
    }
}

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
    /// Views outside Cover view reading this feed, each with the plot width
    /// it draws at (0 for one that only folds the curve into soft bars).
    consumers: Vec<(EntityId, f32)>,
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
            consumers: Vec::new(),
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
        let weak = cx.weak_entity();
        cx.set_global(Shared(weak));
        view
    }

    /// The analysis every consumer reads; only valid to paint from while the
    /// feed runs (it is reset when the last consumer leaves).
    pub fn analyzer(&self) -> &Analyzer {
        &self.analyzer
    }

    pub fn style(&self) -> SpectrumStyle {
        self.style
    }

    pub fn color(&self) -> SpectrumColor {
        self.color
    }

    pub fn gain(&self) -> SpectrumGain {
        self.gain
    }

    /// Whether the feed's loop runs for anyone.
    pub fn is_running(&self) -> bool {
        self.frames.is_some()
    }

    /// A consumer drew a frame from the feed (its canvas prepaint). Without a
    /// paint from anyone for `HIDDEN_AFTER` the window is taken as hidden.
    pub fn mark_painted(&mut self) {
        self.painted_at = Instant::now();
    }

    /// Register (`Some(plot width)`) or drop (`None`) a consumer outside
    /// Cover view. The feed runs while Cover view or any consumer wants it.
    pub fn set_consumer(&mut self, id: EntityId, width: Option<f32>, cx: &mut Context<Self>) {
        let at = self.consumers.iter().position(|(c, _)| *c == id);
        match (at, width) {
            (Some(ix), Some(width)) => self.consumers[ix].1 = width,
            (None, Some(width)) => self.consumers.push((id, width)),
            (Some(ix), None) => {
                self.consumers.swap_remove(ix);
            }
            (None, None) => return,
        }
        self.sync_running(cx);
    }

    /// Paint the current analysis in `style` into `bounds` with the user's
    /// colour and height: the mini spectrum's crisp copy of the feed.
    pub fn paint_into(
        &self,
        style: SpectrumStyle,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let ui_font = window.text_style().font();
        let mono_font = Font {
            family: cx.theme().mono_font_family.clone(),
            ..ui_font.clone()
        };
        let name_font = paint::semibold(&ui_font);
        let frame = Frame {
            analyzer: &self.analyzer,
            gain_db: self.gain.db(),
            style,
            palette: palette(self.color, cx),
            cover_luma: 1.,
            hovered: false,
            reduce_motion: cx.reduce_motion(),
            sweep_phase: (self.sweep_epoch.elapsed().as_secs_f32() / 2.6).fract(),
            readout: None,
            zone_text: &self.zone_text,
            legend: &self.legend,
            ui_font: &ui_font,
            name_font: &name_font,
            mono_font: &mono_font,
        };
        paint::draw(&frame, bounds, window, cx);
    }

    fn sync_running(&mut self, cx: &mut Context<Self>) {
        let running = self.wanted || !self.consumers.is_empty();
        if running == self.frames.is_some() {
            return;
        }
        if running {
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
            cx.notify();
        }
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
        if !wanted {
            self.hover = None;
            self.readout = None;
        }
        self.sync_running(cx);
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
        let points = if self.wanted {
            points_for(style, f32::from(self.bounds.size.width))
        } else {
            let widest = self.consumers.iter().map(|(_, w)| *w).fold(0., f32::max);
            Some(
                points_for(mini::mini_style(style), widest)
                    .map_or(BACKDROP_POINTS, |n| n.max(BACKDROP_POINTS)),
            )
        };
        if let Some(count) = points {
            self.analyzer.set_points(count);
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
        } else if !self.wanted {
            // only the backdrop and the mini spectrum: ambient, capped at 30 fps
            frame_grid::SLOW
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
        let palette = palette(self.color, cx);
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
