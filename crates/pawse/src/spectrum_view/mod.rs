pub mod backdrop;
pub mod mini;
pub(crate) mod paint;
pub mod playlist_waveform;
pub mod quick_menu;
pub mod settings;
pub mod wavetrain;

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use audio_engine::EngineEvent;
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

use crate::cast::CastState;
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
/// into 8–28 soft bars, so 64 log-spaced points is 2–8× oversampled already.
const BACKDROP_POINTS: usize = 64;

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
        SpectrumStyle::Wavetrain3D
        | SpectrumStyle::WavetrainRibbon3D
        | SpectrumStyle::WavetrainMesh3D => Placement::Below(Block {
            gap: 18.,
            min: 140.,
            share: 0.30,
            max: 340.,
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
        SpectrumStyle::Wavetrain3D
        | SpectrumStyle::WavetrainRibbon3D
        | SpectrumStyle::WavetrainMesh3D => 0.22,
    }
}

pub struct SpectrumView {
    analyzer: Analyzer,
    wavetrain: wavetrain::WavetrainHistory,
    style: SpectrumStyle,
    color: SpectrumColor,
    gain: SpectrumGain,
    settings: Settings,
    period: Duration,
    window_visible: bool,
    window_active: bool,
    sleeping: bool,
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
    paint_requested_at: Option<Instant>,
    idle: bool,
    latency_at: Option<Instant>,
    frames: Option<Task<()>>,
    _settings_subscription: Subscription,
    _appearance_subscription: Subscription,
    _visibility_subscription: Subscription,
    _activation_subscription: Subscription,
    _engine_subscription: Subscription,
    _cast_subscription: Subscription,
}

impl SpectrumView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings_subscription =
            cx.observe_global::<SettingsStore>(|this: &mut Self, cx| this.apply_settings(cx));
        let appearance_subscription = cx
            .observe_global::<crate::playlist_appearance::ActivePlaylistAppearance>(
                |this: &mut Self, cx| this.apply_settings(cx),
            );
        let visibility_subscription =
            cx.observe_window_visibility(window, |this: &mut Self, visibility, _, cx| {
                this.set_window_visible(visibility.is_visible(), cx);
            });
        let activation_subscription =
            cx.observe_window_activation(window, |this: &mut Self, window, _cx| {
                this.window_active = window.is_window_active();
            });
        let engine_event_bus = cx.global::<Services>().engine_event_bus.clone();
        let engine_subscription = cx.subscribe(
            &engine_event_bus,
            |this: &mut Self, _, event: &EngineEvent, cx| {
                if matches!(
                    event,
                    EngineEvent::Playing
                        | EngineEvent::Loaded { .. }
                        | EngineEvent::CrossfadeStarted { .. }
                ) {
                    this.wake_from_sleep(cx);
                }
            },
        );
        let cast_subscription =
            cx.observe_global::<CastState>(|this: &mut Self, cx| this.wake_from_sleep(cx));
        let mut view = Self {
            analyzer: Analyzer::new(),
            wavetrain: wavetrain::WavetrainHistory::default(),
            style: SpectrumStyle::default(),
            color: SpectrumColor::default(),
            gain: SpectrumGain::default(),
            settings: Settings::default(),
            period: frame_grid::FAST,
            window_visible: window.is_visible(),
            window_active: window.is_window_active(),
            sleeping: false,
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
            paint_requested_at: None,
            idle: false,
            latency_at: None,
            frames: None,
            _settings_subscription: settings_subscription,
            _appearance_subscription: appearance_subscription,
            _visibility_subscription: visibility_subscription,
            _activation_subscription: activation_subscription,
            _engine_subscription: engine_subscription,
            _cast_subscription: cast_subscription,
        };
        view.analyzer.set_points(DEFAULT_POINTS);
        view.apply_settings(cx);
        let weak = cx.weak_entity();
        cx.set_global(Shared(weak));
        view
    }

    /// The analysis every consumer reads; only valid to paint from while the
    /// feed has demand (it is reset when the last consumer leaves or settles).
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

    /// Whether the feed's loop runs for anyone right now.
    pub fn is_running(&self) -> bool {
        self.frames.is_some()
    }

    /// Whether anyone (Cover view or an ambient consumer) wants this feed.
    pub fn has_demand(&self) -> bool {
        self.wanted || !self.consumers.is_empty()
    }

    /// A consumer drew a frame from the feed (its canvas prepaint). Clears any
    /// pending unpainted timer for platforms without native occlusion events.
    pub fn mark_painted(&mut self) {
        self.painted_at = Instant::now();
        self.paint_requested_at = None;
    }

    /// A consumer called `cx.notify()` expecting a paint soon; starts the
    /// hidden-window fallback clock if one is not already ticking.
    pub fn note_paint_requested(&mut self) {
        self.paint_requested_at.get_or_insert_with(Instant::now);
    }

    fn has_mini_consumer(&self) -> bool {
        self.consumers.iter().any(|(_, w)| *w > 0.)
    }

    fn needs_zones(&self, style: SpectrumStyle) -> bool {
        self.wanted && style == SpectrumStyle::Analyzer
    }

    fn needs_peaks(&self, style: SpectrumStyle) -> bool {
        (self.wanted && paint::uses_peaks(style))
            || (self.has_mini_consumer() && paint::uses_peaks(mini::mini_style(style)))
    }

    fn set_window_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.window_visible == visible {
            return;
        }
        self.window_visible = visible;
        if visible {
            self.painted_at = Instant::now();
            self.paint_requested_at = None;
            if cx.global::<Services>().is_playing.load(Ordering::Relaxed) {
                self.sleeping = false;
            }
        }
        self.sync_running(cx);
    }

    fn wake_from_sleep(&mut self, cx: &mut Context<Self>) {
        if !self.has_demand() {
            return;
        }
        self.sleeping = false;
        self.sync_running(cx);
    }

    fn deactivate_tap(&mut self) {
        if let Some(tap) = self.tap.take() {
            tap.set_active(false);
        }
    }

    /// Register (`Some(plot width)`) or drop (`None`) a consumer outside
    /// Cover view. The feed runs while Cover view or any consumer wants it.
    pub fn set_consumer(&mut self, id: EntityId, width: Option<f32>, cx: &mut Context<Self>) {
        let at = self.consumers.iter().position(|(c, _)| *c == id);
        let added_or_changed = match (at, width) {
            (Some(ix), Some(width)) => {
                let prev = self.consumers[ix].1;
                self.consumers[ix].1 = width;
                prev == 0. && width > 0.
            }
            (None, Some(width)) => {
                self.consumers.push((id, width));
                true
            }
            (Some(ix), None) => {
                self.consumers.swap_remove(ix);
                false
            }
            (None, None) => return,
        };
        if added_or_changed && self.sleeping {
            // Wake once if playback is active so the new consumer sees audio right away.
            if cx.global::<Services>().is_playing.load(Ordering::Relaxed) {
                self.sleeping = false;
            }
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
            wavetrain: &self.wavetrain,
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

    /// Paint the inline moving waveform for the currently playing playlist row.
    pub fn paint_playlist_waveform(
        &self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let phase = self.sweep_epoch.elapsed().as_secs_f32() * 3.4;
        playlist_waveform::paint_live(&self.analyzer, phase, bounds, window, cx);
    }

    fn sync_running(&mut self, cx: &mut Context<Self>) {
        let has_demand = self.has_demand();
        if !has_demand {
            self.sleeping = false;
            self.paint_requested_at = None;
            if self.frames.take().is_some() || self.tap.is_some() {
                self.deactivate_tap();
                self.analyzer.reset();
                self.wavetrain.reset();
                cx.notify();
            }
            return;
        }
        let should_run = self.window_visible && !self.sleeping;
        if should_run == self.frames.is_some() {
            return;
        }
        if should_run {
            self.sync_tap(cx);
            self.last_tick = Instant::now();
            self.painted_at = self.last_tick;
            self.paint_requested_at = None;
            self.idle = false;
            self.frames = Some(cx.spawn(async move |this, cx| {
                loop {
                    let Ok(Some(wait)) = this.update(cx, |view, cx| view.tick(cx)) else {
                        return;
                    };
                    cx.background_executor().timer(wait).await;
                }
            }));
        } else {
            self.frames = None;
            self.deactivate_tap();
            self.paint_requested_at = None;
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
        if wanted {
            if cx.global::<Services>().is_playing.load(Ordering::Relaxed) {
                self.sleeping = false;
            }
        } else {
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
        let effective = crate::playlist_appearance::effective_spectrum(cx);
        let style = effective.style;
        let active_style = effective_style(style, cx);
        let settings = Settings {
            smoothing_octaves: effective.smoothing.octaves(active_style),
            tilt_db_per_octave: effective.tilt.db_per_octave(),
            release_seconds: release_seconds(active_style),
        };
        self.period = match effective.frame_rate {
            SpectrumFrameRate::HighRefresh => frame_grid::FASTEST,
            SpectrumFrameRate::Smooth => frame_grid::FAST,
            SpectrumFrameRate::Efficient => frame_grid::SLOW,
        };
        let (color, gain) = (effective.color, effective.gain);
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

    fn tick(&mut self, cx: &mut Context<Self>) -> Option<Duration> {
        if !self.has_demand() || !self.window_visible {
            self.frames = None;
            self.deactivate_tap();
            self.paint_requested_at = None;
            return None;
        }
        self.sync_tap(cx);
        let style = effective_style(self.style, cx);
        let has_mini = self.has_mini_consumer();
        let points = if self.wanted {
            points_for(style, f32::from(self.bounds.size.width))
        } else if has_mini {
            let widest = self.consumers.iter().map(|(_, w)| *w).fold(0., f32::max);
            Some(
                points_for(mini::mini_style(style), widest)
                    .map_or(BACKDROP_POINTS, |n| n.max(BACKDROP_POINTS)),
            )
        } else {
            Some(BACKDROP_POINTS)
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
        let needs_peaks = self.needs_peaks(style);
        let needs_zones = self.needs_zones(style);
        let wants_wavetrain = (self.wanted && style.is_wavetrain())
            || (has_mini && mini::mini_style(style).is_wavetrain());
        let settled = if self.wanted || has_mini {
            self.analyzer.is_settled(needs_peaks)
                && (!wants_wavetrain || self.wavetrain.is_settled())
        } else {
            let (_, floor_db) = paint::bar_range(style, self.gain.db());
            self.analyzer.is_settled_below(floor_db - 2.0)
        };
        if rate.is_none() && settled {
            if !self.idle {
                // One clean zero frame so consumers clear residual bars before sleep.
                self.analyzer.reset();
                self.wavetrain.reset();
                self.idle = true;
                cx.notify();
            }
            let playing = cx.global::<Services>().is_playing.load(Ordering::Relaxed);
            if !playing {
                self.sleeping = true;
                self.frames = None;
                self.deactivate_tap();
                self.paint_requested_at = None;
                return None;
            }
            return Some(IDLE_POLL);
        }
        if std::mem::take(&mut self.idle) {
            self.painted_at = now;
            self.paint_requested_at = None;
        }
        if self
            .paint_requested_at
            .is_some_and(|at| now.saturating_duration_since(at) > HIDDEN_AFTER)
        {
            cx.notify();
            return Some(IDLE_POLL);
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
        self.analyzer
            .update_with(rate, dt, needs_zones, needs_peaks);
        if wants_wavetrain {
            let range = paint::bar_range(style, self.gain.db());
            self.wavetrain.push_frame(
                self.analyzer.frequencies(),
                self.analyzer.levels(),
                range,
                dt,
            );
        }
        if needs_zones && now.duration_since(self.zone_text_at) >= ZONE_TEXT_REFRESH {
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
        if self.wanted {
            self.refresh_readout(style, now);
            self.note_paint_requested();
        }
        cx.notify();
        let period = ambient_or_active_period(
            cx.reduce_motion(),
            self.wanted,
            self.window_active,
            self.period,
        );
        Some(frame_grid::wait(period, Duration::ZERO))
    }
}

/// Frame cadence for the spectrum loop:
/// - Reduce motion: 15 fps (`SLOWEST`).
/// - Ambient only (backdrop / mini spectrum, outside Cover view): 30 fps
///   focused (`SLOW`), stepping down to 15 fps (`SLOWEST`) when unfocused.
/// - Cover view: user's chosen `period` when focused, capped at 60 fps (`FAST`)
///   when unfocused.
pub(crate) fn ambient_or_active_period(
    reduce_motion: bool,
    cover_wanted: bool,
    window_active: bool,
    configured: Duration,
) -> Duration {
    if reduce_motion {
        frame_grid::SLOWEST
    } else if !cover_wanted {
        if window_active {
            frame_grid::SLOW
        } else {
            frame_grid::SLOWEST
        }
    } else if window_active {
        configured
    } else {
        configured.max(frame_grid::FAST)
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
        let effective = crate::playlist_appearance::effective_spectrum(cx);
        let expected_settings = Settings {
            smoothing_octaves: effective.smoothing.octaves(style),
            tilt_db_per_octave: effective.tilt.db_per_octave(),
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
                            this.mark_painted();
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
                                wavetrain: &this.wavetrain,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ambient_period_throttles_when_unfocused_and_respects_reduce_motion() {
        assert_eq!(
            ambient_or_active_period(false, false, true, frame_grid::FASTEST),
            frame_grid::SLOW
        );
        assert_eq!(
            ambient_or_active_period(false, false, false, frame_grid::FASTEST),
            frame_grid::SLOWEST
        );
        assert_eq!(
            ambient_or_active_period(true, true, true, frame_grid::FASTEST),
            frame_grid::SLOWEST
        );
        assert_eq!(
            ambient_or_active_period(false, true, true, frame_grid::FASTEST),
            frame_grid::FASTEST
        );
        assert_eq!(
            ambient_or_active_period(false, true, false, frame_grid::FASTEST),
            frame_grid::FAST
        );
        assert_eq!(
            ambient_or_active_period(false, true, false, frame_grid::SLOW),
            frame_grid::SLOW
        );
    }
}
