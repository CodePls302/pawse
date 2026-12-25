use gpui::{App, AppContext, BorrowAppContext, Global};
use similar_tracks::{Analysis, Options, SimilarTracks, adapter_name};

use crate::library_service::LibraryEvent;
use crate::services::Services;
use crate::settings_store::SettingsStore;

mod actions;
mod autoplay;
pub mod genres;
mod indexing;
mod menu;

pub use actions::OnApplied;
pub use autoplay::{continue_ended_queue, set_queue_refresh};
pub use indexing::open as open_indexing;
pub use menu::queue_menu;
pub use similar_tracks::Familiarity;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Gpu {
    #[default]
    Unchecked,
    Checking,
    Found,
    Missing,
}

#[derive(Default)]
struct State {
    running: Option<Analysis>,
    queue_refresh: Option<OnApplied>,
    gpu: Gpu,
}

impl Global for State {}

pub fn setup(cx: &mut App) {
    cx.set_global(State::default());
    let bus = cx.global::<Services>().library_event_bus.clone();
    cx.subscribe(&bus, |_, event: &LibraryEvent, cx| {
        if matches!(
            event,
            LibraryEvent::CatalogChanged | LibraryEvent::RemoteSyncFinished { .. }
        ) {
            request_pass(cx);
        }
    })
    .detach();
    if cx.global::<SettingsStore>().similar_tracks_enabled() {
        start(cx);
    }
}

fn check_gpu(cx: &mut App) {
    cx.global_mut::<State>().gpu = Gpu::Checking;
    let check = cx.background_spawn(async { adapter_name() });
    cx.spawn(async move |cx| {
        let adapter = check.await;
        cx.update(|cx| {
            match &adapter {
                Some(name) => log::info!("similar tracks: graphics adapter {name}"),
                None => log::warn!(
                    "similar tracks: no hardware graphics adapter, sound analysis is unavailable"
                ),
            }
            let missing = adapter.is_none();
            cx.global_mut::<State>().gpu = match adapter {
                Some(_) => Gpu::Found,
                None => Gpu::Missing,
            };
            if cx.global::<SettingsStore>().similar_tracks_enabled() {
                start(cx);
            }
            if missing {
                cx.update_global::<SettingsStore, _>(|_, _| {});
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

pub fn set_enabled(enabled: bool, cx: &mut App) {
    if enabled {
        start(cx);
    } else {
        stop(cx);
    }
}

pub fn gpu_missing(cx: &App) -> bool {
    cx.try_global::<State>()
        .is_some_and(|state| state.gpu == Gpu::Missing)
}

pub fn is_running(cx: &App) -> bool {
    cx.try_global::<State>()
        .is_some_and(|state| state.running.is_some())
}

pub fn current(cx: &App) -> Option<SimilarTracks> {
    cx.try_global::<State>()?
        .running
        .as_ref()
        .map(|running| running.similar().clone())
}

pub fn shutdown(cx: &mut App) {
    stop(cx);
}

fn request_pass(cx: &App) {
    if let Some(running) = cx.try_global::<State>().and_then(|s| s.running.as_ref()) {
        running.request_pass();
    }
}

fn start(cx: &mut App) {
    let Some(state) = cx.try_global::<State>() else {
        return;
    };
    if state.running.is_some() {
        return;
    }
    match state.gpu {
        Gpu::Found => {}
        Gpu::Unchecked => return check_gpu(cx),
        Gpu::Checking | Gpu::Missing => return,
    }
    let Some(model_dir) = dirs::data_dir().map(|dir| dir.join("pawse").join("models")) else {
        log::error!("similar tracks: no data directory for the model");
        return;
    };
    let scratch = dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("pawse")
        .join("analysis");
    let services = cx.global::<Services>();
    let started = Analysis::start(
        services.library.repo(),
        services.remote_media.clone(),
        model_dir,
        &scratch,
        Options::default(),
    );
    let (analysis, announcements) = match started {
        Ok(started) => started,
        Err(e) => {
            log::error!("similar tracks: could not start the analysis thread: {e}");
            return;
        }
    };
    cx.global_mut::<State>().running = Some(analysis);
    cx.spawn(async move |cx| {
        while announcements.recv_async().await.is_ok() {
            cx.update(|cx| {
                let bus = cx.global::<Services>().library_event_bus.clone();
                bus.update(cx, |_, cx| cx.emit(LibraryEvent::SoundGenresChanged));
            });
        }
    })
    .detach();
}

fn stop(cx: &mut App) {
    if cx.try_global::<State>().is_none() {
        return;
    }
    drop(cx.global_mut::<State>().running.take());
}
