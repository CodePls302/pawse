//! Optional per-playlist theme and spectrum overrides.
//!
//! Overrides are stored on each playlist in SQLite (`theme_override`,
//! `spectrum_override`) and NEVER written back to `settings.json`. When playback
//! is actively playing a playlist with overrides, [`ActivePlaylistAppearance`]
//! exposes them as the effective runtime theme and spectrum settings; whenever
//! playback pauses, stops, ends, clears, or switches away from that playlist,
//! the app immediately reverts to the user's normal settings.

use std::sync::atomic::Ordering;

pub use app_core::playlist_look::{
    EffectiveSpectrumSettings, PlaylistSpectrumOverride, describe_overrides,
    resolve_active_playlist_id, resolve_spectrum, resolve_theme,
};
use audio_engine::EngineEvent;
use gpui::{App, AppContext, Context, Entity, Global, Subscription, WeakEntity};

use crate::library_service::LibraryEvent;
use crate::playback_queue::RepeatMode;
use crate::services::Services;
use crate::settings_store::{SettingsStore, ThemeChoice, apply_theme};

/// Live runtime playlist appearance override state (GPUI global).
/// Views observe this global alongside `SettingsStore` to react immediately when
/// entering, updating, or leaving a themed playlist.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ActivePlaylistAppearance {
    pub playlist_id: Option<i64>,
    pub theme_override: Option<ThemeChoice>,
    pub spectrum_override: Option<PlaylistSpectrumOverride>,
}

impl Global for ActivePlaylistAppearance {}

pub fn active(cx: &App) -> ActivePlaylistAppearance {
    cx.try_global::<ActivePlaylistAppearance>()
        .cloned()
        .unwrap_or_default()
}

pub fn has_active_theme_override(cx: &App) -> bool {
    cx.try_global::<ActivePlaylistAppearance>()
        .is_some_and(|a| a.theme_override.is_some())
}

pub fn has_active_spectrum_override(cx: &App) -> bool {
    cx.try_global::<ActivePlaylistAppearance>()
        .is_some_and(|a| a.spectrum_override.is_some())
}

pub fn effective_theme(cx: &App) -> ThemeChoice {
    let user_theme = cx.global::<SettingsStore>().theme();
    let active = active(cx);
    resolve_theme(&user_theme, active.theme_override.as_ref())
}

/// The user's own spectrum settings.
fn spectrum_from_store(store: &SettingsStore) -> EffectiveSpectrumSettings {
    EffectiveSpectrumSettings {
        visible: store.spectrum_visible(),
        style: store.spectrum_style(),
        color: store.spectrum_color(),
        gain: store.spectrum_gain(),
        tilt: store.spectrum_tilt(),
        smoothing: store.spectrum_smoothing(),
        frame_rate: store.spectrum_frame_rate(),
        backdrop: store.spectrum_backdrop(),
        backdrop_blur: store.spectrum_backdrop_blur(),
        backdrop_opacity: store.spectrum_backdrop_opacity(),
        track_spectrum_preview: store.track_spectrum_preview(),
    }
}

pub fn effective_spectrum(cx: &App) -> EffectiveSpectrumSettings {
    let base = spectrum_from_store(cx.global::<SettingsStore>());
    let active = cx.try_global::<ActivePlaylistAppearance>();
    resolve_spectrum(base, active.and_then(|a| a.spectrum_override.as_ref()))
}

/// Re-apply the effective runtime theme (playlist override if active, else user's saved theme).
pub fn apply_effective_theme(cx: &mut App) {
    let choice = effective_theme(cx);
    apply_theme(&choice, cx);
    crate::cover_skin::reapply(cx);
    cx.refresh_windows();
}

struct ControllerHandle(WeakEntity<PlaylistAppearanceController>);

impl Global for ControllerHandle {}

struct PlaylistAppearanceController {
    playing_intent: bool,
    last_applied_theme: Option<ThemeChoice>,
    last_had_theme_override: bool,
    _subs: Vec<Subscription>,
}

impl PlaylistAppearanceController {
    fn new(cx: &mut Context<Self>) -> Self {
        let services = cx.global::<Services>();
        let engine_bus = services.engine_event_bus.clone();
        let library_bus = services.library_event_bus.clone();
        let playback_status = services.playback_status.clone();
        let initial_playing = services.is_playing.load(Ordering::Relaxed);

        let subs = vec![
            cx.subscribe(
                &engine_bus,
                |this, _, event: &EngineEvent, cx| match event {
                    EngineEvent::Playing => {
                        this.playing_intent = true;
                        this.reconcile(cx);
                    }
                    EngineEvent::Paused | EngineEvent::Stopped | EngineEvent::Error(_) => {
                        this.playing_intent = false;
                        this.reconcile(cx);
                    }
                    EngineEvent::TrackEnded => {
                        let services = cx.global::<Services>();
                        let queue = services.playback_queue.borrow();
                        let still_advancing = queue.current_track().is_some()
                            && queue.repeat() != RepeatMode::StopAfterTrack;
                        drop(queue);
                        if !still_advancing {
                            this.playing_intent = false;
                            this.reconcile(cx);
                        }
                    }
                    EngineEvent::Loaded { .. } | EngineEvent::Preparing { .. } => {
                        this.reconcile(cx);
                    }
                    EngineEvent::PositionChanged(_)
                    | EngineEvent::Buffering(_)
                    | EngineEvent::CrossfadeStarted { .. } => {}
                },
            ),
            cx.subscribe(&library_bus, |this, _, event: &LibraryEvent, cx| {
                if matches!(
                    event,
                    LibraryEvent::QueueChanged
                        | LibraryEvent::PlaylistsChanged
                        | LibraryEvent::CatalogChanged
                ) {
                    this.reconcile(cx);
                }
            }),
            cx.subscribe(
                &playback_status,
                |this, _, event: &crate::playback_status::StatusChanged, cx| {
                    if event.track_changed {
                        this.reconcile(cx);
                    }
                },
            ),
            cx.observe_global::<SettingsStore>(|this, cx| {
                this.reconcile(cx);
            }),
        ];

        let mut controller = Self {
            playing_intent: initial_playing,
            last_applied_theme: None,
            last_had_theme_override: false,
            _subs: subs,
        };
        controller.reconcile(cx);
        controller
    }

    fn reconcile(&mut self, cx: &mut Context<Self>) {
        let services = cx.global::<Services>();
        let (source, has_current_track) = {
            let queue = services.playback_queue.borrow();
            (queue.source(), queue.current_track().is_some())
        };
        let is_playing = services.is_playing.load(Ordering::Relaxed);
        let active_pid = resolve_active_playlist_id(
            source,
            has_current_track,
            is_playing || self.playing_intent,
        );

        let next = if let Some(pid) = active_pid {
            services
                .library
                .playlists()
                .into_iter()
                .find(|p| p.id == pid)
                .map(|summary| {
                    let theme_override = summary
                        .theme_override
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .map(ThemeChoice::from_key);
                    let spec =
                        PlaylistSpectrumOverride::parse_json(summary.spectrum_override.as_deref());
                    ActivePlaylistAppearance {
                        playlist_id: Some(pid),
                        theme_override,
                        spectrum_override: (!spec.is_empty()).then_some(spec),
                    }
                })
                .unwrap_or_default()
        } else {
            ActivePlaylistAppearance::default()
        };

        let prev = active(cx);
        let state_changed = prev != next;
        let user_theme = cx.global::<SettingsStore>().theme();
        let desired_theme = resolve_theme(&user_theme, next.theme_override.as_ref());
        let has_theme_override = next.theme_override.is_some();

        if state_changed {
            cx.set_global(next);
        }

        let theme_transition = self.last_applied_theme.as_ref() != Some(&desired_theme)
            || self.last_had_theme_override != has_theme_override;

        if theme_transition && (self.last_applied_theme.is_some() || has_theme_override) {
            self.last_applied_theme = Some(desired_theme.clone());
            self.last_had_theme_override = has_theme_override;
            apply_theme(&desired_theme, cx);
            crate::cover_skin::reapply(cx);
            cx.refresh_windows();
        } else {
            self.last_applied_theme = Some(desired_theme);
            self.last_had_theme_override = has_theme_override;
            if state_changed {
                cx.refresh_windows();
            }
        }
    }
}

/// Install the app-level playlist appearance controller. Called once during startup in `main.rs`.
pub fn setup(cx: &mut App) {
    cx.set_global(ActivePlaylistAppearance::default());
    let controller = cx.new(PlaylistAppearanceController::new);
    let weak = controller.downgrade();
    // Keep controller alive via a leaked/global strong entity handle.
    cx.set_global(ControllerOwner(controller));
    cx.set_global(ControllerHandle(weak));
}

struct ControllerOwner(#[allow(dead_code)] Entity<PlaylistAppearanceController>);

impl Global for ControllerOwner {}

/// Force an immediate re-sync (e.g. after bundled themes finish loading).
pub fn refresh(cx: &mut App) {
    if let Some(entity) = cx
        .try_global::<ControllerHandle>()
        .and_then(|h| h.0.upgrade())
    {
        entity.update(cx, |this, cx| this.reconcile(cx));
    }
}
