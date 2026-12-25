use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use audio_engine::EngineEvent;
use gpui::{App, AppContext, BackgroundExecutor, Entity, Global, SharedString, Task};
use online::scrobbling::{
    CapturedMeta, Listener, captured_meta, love_meta, rewriter, targets, unix_now,
};
use scrobble::{Love, Rewriter, Scrobble, ScrobbleHandle, ScrobbleTarget, StatusEvent, TargetId};

use crate::library_service::LibraryEvent;
use crate::localization::tr;
use crate::scrobble_store::LibraryScrobbleStore;
use crate::servers::ServerKind;
use crate::services::Services;
use crate::settings_store::SettingsStore;

#[derive(Default)]
pub struct ScrobbleStatus {
    pub auth_failed: HashSet<TargetId>,
}

pub struct ScrobbleService {
    state: Rc<RefCell<BridgeState>>,
    status: Entity<ScrobbleStatus>,
}

impl Global for ScrobbleService {}

impl ScrobbleService {
    pub fn status(&self) -> Entity<ScrobbleStatus> {
        self.status.clone()
    }
}

struct BridgeState {
    listener: Listener,
    loves: flume::Sender<Love>,
    notified: HashMap<TargetId, String>,
}

pub fn setup(cx: &mut App) {
    let (status_tx, status_rx) = flume::unbounded();
    let repo = cx.global::<Services>().library.repo();
    import_legacy_queue(&repo);
    let store = Arc::new(LibraryScrobbleStore::new(repo));
    let targets = build_targets(cx);
    let active = !targets.is_empty();
    let handle = ScrobbleHandle::spawn(store, targets, compile_rewriter(cx), status_tx);
    let loves = spawn_love_writer(cx.background_executor(), handle.clone());
    let first_artist_only = cx.global::<SettingsStore>().scrobble().first_artist_only;
    let executor = cx.background_executor().clone();
    let listener = Listener::new(handle, active, first_artist_only, move |write| {
        executor.spawn(async move { write() }).detach();
    });
    let state = Rc::new(RefCell::new(BridgeState {
        listener,
        loves,
        notified: HashMap::new(),
    }));
    let status = cx.new(|_| ScrobbleStatus::default());
    cx.set_global(ScrobbleService {
        state: state.clone(),
        status: status.clone(),
    });

    let notify_state = state.clone();
    cx.spawn(async move |cx| {
        while let Ok(event) = status_rx.recv_async().await {
            status.update(cx, |status, cx| {
                match event {
                    StatusEvent::AuthFailed { target, message } => {
                        status.auth_failed.insert(target);
                        report_failure(cx, &notify_state, target, message);
                    }
                    StatusEvent::Rejected { target, message } => {
                        report_failure(cx, &notify_state, target, message);
                    }
                }
                cx.notify();
            });
        }
    })
    .detach();

    let services = cx.global::<Services>();
    let engine_event_bus = services.engine_event_bus.clone();
    let library_event_bus = services.library_event_bus.clone();

    {
        let state = state.clone();
        cx.subscribe(&engine_event_bus, move |_, event: &EngineEvent, cx| {
            on_engine_event(cx, &state, event);
        })
        .detach();
    }
    {
        cx.subscribe(&library_event_bus, move |_, event: &LibraryEvent, cx| {
            on_library_event(cx, &state, event);
        })
        .detach();
    }
}

fn spawn_love_writer(executor: &BackgroundExecutor, handle: ScrobbleHandle) -> flume::Sender<Love> {
    let (tx, rx) = flume::unbounded::<Love>();
    executor
        .spawn(async move {
            while let Ok(love) = rx.recv_async().await {
                handle.love(love);
            }
        })
        .detach();
    tx
}

pub fn apply_settings(cx: &mut App) {
    let targets = build_targets(cx);
    let active = !targets.is_empty();
    let first_artist_only = cx.global::<SettingsStore>().scrobble().first_artist_only;
    let Some(service) = cx.try_global::<ScrobbleService>() else {
        return;
    };
    let state = service.state.clone();
    let status = service.status.clone();
    {
        let mut st = state.borrow_mut();
        st.listener.active = active;
        st.listener.first_artist_only = first_artist_only;
        st.notified.clear();
        st.listener.handle().configure(targets);
    }
    status.update(cx, |status, cx| {
        status.auth_failed.clear();
        cx.notify();
    });
}

pub fn apply_rewrite(cx: &mut App) {
    let rewriter = compile_rewriter(cx);
    let Some(service) = cx.try_global::<ScrobbleService>() else {
        return;
    };
    service
        .state
        .borrow()
        .listener
        .handle()
        .set_rewriter(rewriter);
}

fn compile_rewriter(cx: &App) -> Rewriter {
    rewriter(&cx.global::<SettingsStore>().scrobble().rewrite)
}

fn build_targets(cx: &App) -> Vec<Box<dyn ScrobbleTarget>> {
    targets(
        cx.global::<SettingsStore>().scrobble(),
        crate::remote_settings::remote_servers(cx),
        &cx.global::<Services>().library.repo(),
    )
}

fn report_failure(
    cx: &mut App,
    state: &Rc<RefCell<BridgeState>>,
    target: TargetId,
    message: String,
) {
    if state
        .borrow()
        .notified
        .get(&target)
        .is_some_and(|last| last == &message)
    {
        return;
    }
    let title = target_title(cx, target);
    if crate::error_bridge::push_background_error(cx, title, message.clone()) {
        state.borrow_mut().notified.insert(target, message);
    }
}

fn target_title(cx: &App, target: TargetId) -> SharedString {
    match target {
        TargetId::Lastfm => SharedString::from("Last.fm"),
        TargetId::Librefm => SharedString::from("Libre.fm"),
        TargetId::ListenBrainz => SharedString::from("ListenBrainz"),
        TargetId::CsvLog => tr().scrobble_csv.clone(),
        TargetId::Server(source_id) => server_title(cx, source_id),
    }
}

fn server_title(cx: &App, source_id: i64) -> SharedString {
    cx.global::<Services>()
        .library
        .repo()
        .sources()
        .unwrap_or_default()
        .into_iter()
        .find(|source| source.id == source_id)
        .and_then(|source| {
            let kind = ServerKind::parse(&source.kind)?;
            Some(SharedString::from(format!(
                "{} · {}",
                kind.title(),
                source.uri
            )))
        })
        .unwrap_or_else(|| SharedString::from("Server"))
}

pub fn finalize_on_quit(cx: &mut App) -> Option<Task<()>> {
    let state = cx
        .try_global::<ScrobbleService>()
        .map(|s| s.state.clone())?;
    let write = state.borrow_mut().listener.last_write()?;
    Some(cx.background_executor().spawn(async move { write() }))
}

fn on_engine_event(cx: &mut App, state: &Rc<RefCell<BridgeState>>, event: &EngineEvent) {
    match event {
        EngineEvent::Loaded { duration, .. } => {
            let first_artist_only = state.borrow().listener.first_artist_only;
            let meta = read_current_meta(cx, first_artist_only);
            let is_playing = cx.global::<Services>().is_playing.load(Ordering::Relaxed);
            state
                .borrow_mut()
                .listener
                .loaded(meta, *duration, is_playing);
        }
        EngineEvent::Playing => state.borrow_mut().listener.playing(),
        EngineEvent::Paused => state.borrow_mut().listener.paused(),
        EngineEvent::TrackEnded | EngineEvent::Stopped => state.borrow_mut().listener.ended(),
        _ => {}
    }
}

fn on_library_event(cx: &mut App, state: &Rc<RefCell<BridgeState>>, event: &LibraryEvent) {
    let LibraryEvent::TrackLikedChanged { track_id, liked } = event else {
        return;
    };
    let first_artist_only = {
        let st = state.borrow();
        if !st.listener.active {
            return;
        }
        st.listener.first_artist_only
    };
    let Some((artist, title)) = read_track_meta(cx, *track_id, first_artist_only) else {
        return;
    };
    if artist.is_empty() || title.is_empty() {
        return;
    }
    let love = Love {
        track_id: Some(*track_id),
        artist,
        title,
        loved: *liked,
        at: unix_now(),
    };
    let _ = state.borrow().loves.send(love);
}

fn read_current_meta(cx: &App, first_artist_only: bool) -> Option<CapturedMeta> {
    let services = cx.global::<Services>();
    let queue = services.playback_queue.borrow();
    let track = queue.current_track()?;
    Some(captured_meta(
        &*services.library.repo(),
        track,
        first_artist_only,
    ))
}

fn read_track_meta(cx: &App, track_id: i64, first_artist_only: bool) -> Option<(String, String)> {
    love_meta(
        &*cx.global::<Services>().library.repo(),
        track_id,
        first_artist_only,
    )
}

fn import_legacy_queue(repo: &Arc<dyn music_library::LibraryRepository>) {
    let Some(path) = dirs::config_dir().map(|dir| dir.join("pawse").join("scrobble_queue.json"))
    else {
        return;
    };
    import_queue_file(repo, &path);
}

fn import_queue_file(repo: &Arc<dyn music_library::LibraryRepository>, path: &Path) {
    if !path.exists() {
        return;
    }
    let raw = std::fs::read_to_string(path).unwrap_or_default();
    let items = legacy_items(&raw);
    if items.is_empty() && !raw.trim().is_empty() {
        let kept = path.with_extension("json.unreadable");
        let _ = std::fs::remove_file(&kept);
        if let Err(e) = std::fs::rename(path, &kept) {
            log::warn!("scrobble: could not set the unreadable queue file aside: {e}");
        }
        return;
    }
    let kept = path.with_extension("json.imported");
    let _ = std::fs::remove_file(&kept);
    if let Err(e) = std::fs::rename(path, &kept) {
        log::error!("scrobble: refusing to import the old queue, cannot claim the file: {e}");
        return;
    }
    let (plays, loves) = import_items(repo, &items);
    log::info!("scrobble: imported {plays} play(s) and {loves} love(s) from the old queue file");
}

fn import_items(
    repo: &Arc<dyn music_library::LibraryRepository>,
    items: &[LegacyItem],
) -> (usize, usize) {
    let mut plays = 0usize;
    let mut loves = 0usize;
    for item in items {
        let keys: Vec<_> = item
            .targets
            .iter()
            .filter_map(|key| TargetId::from_key(key).map(|target| target.key()))
            .collect();
        if keys.is_empty() {
            continue;
        }
        let targets: Vec<&str> = keys.iter().map(|key| key.as_ref()).collect();
        match &item.event {
            LegacyEvent::Scrobble(scrobble) => {
                let play = music_library::models::NewPlay {
                    track_id: None,
                    artist: scrobble.artist.clone(),
                    title: scrobble.title.clone(),
                    album: scrobble.album.clone(),
                    album_artist: scrobble.album_artist.clone(),
                    track_number: scrobble.track_number,
                    duration_secs: scrobble.duration_secs,
                    played_secs: None,
                    started_at: scrobble.timestamp,
                    qualified: true,
                };
                match repo.record_play(&play, &targets) {
                    Ok(_) => plays += 1,
                    Err(e) => log::warn!("scrobble: failed to import a queued play: {e}"),
                }
            }
            LegacyEvent::Love {
                artist,
                title,
                love,
            } => {
                let record = music_library::models::NewLove {
                    track_id: None,
                    artist: artist.clone(),
                    title: title.clone(),
                    loved: *love,
                    at: unix_now(),
                };
                match repo.record_love(&record, &targets) {
                    Ok(_) => loves += 1,
                    Err(e) => log::warn!("scrobble: failed to import a queued love: {e}"),
                }
            }
        }
    }
    (plays, loves)
}

#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum LegacyEvent {
    Scrobble(Scrobble),
    Love {
        artist: String,
        title: String,
        love: bool,
    },
}

#[derive(serde::Deserialize)]
struct LegacyItem {
    event: LegacyEvent,
    targets: Vec<String>,
}

#[derive(serde::Deserialize)]
struct LegacyFile {
    items: Vec<serde_json::Value>,
}

fn legacy_items(raw: &str) -> Vec<LegacyItem> {
    if raw.trim().is_empty() {
        return Vec::new();
    }
    if let Ok(file) = serde_json::from_str::<LegacyFile>(raw) {
        let total = file.items.len();
        let items: Vec<LegacyItem> = file
            .items
            .into_iter()
            .filter_map(|value| serde_json::from_value::<LegacyItem>(value).ok())
            .collect();
        if items.len() < total {
            log::warn!(
                "scrobble: skipped {} unreadable item(s) in the old queue file",
                total - items.len()
            );
        }
        return items;
    }
    match serde_json::from_str::<Vec<Scrobble>>(raw) {
        Ok(legacy) => legacy
            .into_iter()
            .map(|scrobble| LegacyItem {
                event: LegacyEvent::Scrobble(scrobble),
                targets: vec!["lastfm".to_string()],
            })
            .collect(),
        Err(e) => {
            log::warn!("scrobble: the old queue file is unreadable, skipping import: {e}");
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use music_library::SqliteLibrary;

    use super::*;

    fn repo() -> (Arc<dyn music_library::LibraryRepository>, PathBuf) {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join("pawse-scrobble-import");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!(
            "test-{}-{}.db",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_file(&path);
        (Arc::new(SqliteLibrary::open_at(&path).unwrap()), path)
    }

    #[test]
    fn a_v2_queue_file_is_imported_with_its_targets() {
        let raw = r#"{"version":2,"items":[
            {"id":1,"event":{"kind":"scrobble","artist":"Tool","title":"Pneuma",
             "album":null,"duration_secs":713,"timestamp":1700000000},
             "targets":["lastfm","listen_brainz"]},
            {"id":2,"event":{"kind":"love","artist":"Tool","title":"Pneuma","love":true},
             "targets":["lastfm"]}
        ]}"#;
        let items = legacy_items(raw);
        assert_eq!(items.len(), 2);

        let (repo, path) = repo();
        let (plays, loves) = import_items(&repo, &items);

        assert_eq!((plays, loves), (1, 1));
        assert_eq!(repo.pending_scrobble_count(&["lastfm"]).unwrap(), 2);
        assert_eq!(repo.pending_scrobble_count(&["listen_brainz"]).unwrap(), 1);
        let imported = repo.pending_plays("lastfm", 10).unwrap();
        assert_eq!(imported[0].title, "Pneuma");
        assert_eq!(imported[0].started_at, 1_700_000_000);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_v1_bare_array_is_imported_as_lastfm_plays() {
        let raw = r#"[{"artist":"Tool","title":"Pneuma","album":null,
                       "duration_secs":713,"timestamp":1700000000}]"#;
        let items = legacy_items(raw);

        let (repo, path) = repo();
        let (plays, loves) = import_items(&repo, &items);

        assert_eq!((plays, loves), (1, 0));
        assert_eq!(repo.pending_scrobble_count(&["lastfm"]).unwrap(), 1);
        assert_eq!(repo.pending_scrobble_count(&["csv_log"]).unwrap(), 0);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn an_unknown_target_is_dropped_without_losing_the_rest() {
        let raw = r#"{"version":2,"items":[
            {"id":1,"event":{"kind":"scrobble","artist":"A","title":"T","album":null,
             "duration_secs":180,"timestamp":1},"targets":["lastfm","maloja"]},
            {"id":2,"event":{"kind":"scrobble","artist":"B","title":"U","album":null,
             "duration_secs":180,"timestamp":2},"targets":["maloja"]}
        ]}"#;
        let (repo, path) = repo();
        let (plays, _) = import_items(&repo, &legacy_items(raw));

        assert_eq!(plays, 1);
        assert_eq!(repo.pending_scrobble_count(&["lastfm"]).unwrap(), 1);
        let _ = std::fs::remove_file(&path);
    }

    fn queue_file(contents: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join("pawse-queue-import");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!(
            "q-{}-{}.json",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        for ext in ["json.imported", "json.unreadable"] {
            let _ = std::fs::remove_file(path.with_extension(ext));
        }
        std::fs::write(&path, contents).unwrap();
        path
    }

    const ONE_ITEM: &str = r#"{"version":2,"items":[
        {"id":1,"event":{"kind":"scrobble","artist":"Tool","title":"Pneuma","album":null,
         "duration_secs":713,"timestamp":1700000000},"targets":["lastfm"]}
    ]}"#;

    #[test]
    fn importing_claims_the_file_so_a_second_launch_cannot_double_import() {
        let (repo, db) = repo();
        let path = queue_file(ONE_ITEM);

        import_queue_file(&repo, &path);
        assert_eq!(repo.pending_scrobble_count(&["lastfm"]).unwrap(), 1);
        assert!(
            !path.exists(),
            "the queue file must be claimed, not left behind"
        );
        assert!(path.with_extension("json.imported").exists());

        import_queue_file(&repo, &path);
        assert_eq!(
            repo.pending_scrobble_count(&["lastfm"]).unwrap(),
            1,
            "a second launch must not re-import the same scrobbles"
        );
        let _ = std::fs::remove_file(&db);
    }

    #[test]
    fn a_file_that_parses_to_nothing_is_not_called_imported() {
        let (repo, db) = repo();
        let path = queue_file("{not json");

        import_queue_file(&repo, &path);

        assert!(path.with_extension("json.unreadable").exists());
        assert!(
            !path.with_extension("json.imported").exists(),
            "naming a dropped file 'imported' would hide the loss"
        );
        let _ = std::fs::remove_file(&db);
    }

    #[test]
    fn one_unreadable_entry_does_not_discard_the_whole_queue() {
        let raw = r#"{"version":2,"items":[
            {"id":1,"event":{"kind":"scrobble","artist":"A","title":"T","album":null,
             "duration_secs":180,"timestamp":1},"targets":["lastfm"]},
            {"id":2,"event":{"kind":"nonsense"},"targets":["lastfm"]},
            {"id":3,"event":{"kind":"scrobble","artist":"B","title":"U","album":null,
             "duration_secs":180,"timestamp":2},"targets":["lastfm"]}
        ]}"#;
        let items = legacy_items(raw);
        assert_eq!(
            items.len(),
            2,
            "the two good items must survive the bad one"
        );
    }

    #[test]
    fn an_empty_or_corrupt_queue_file_imports_nothing() {
        assert!(legacy_items("").is_empty());
        assert!(legacy_items("   ").is_empty());
        assert!(legacy_items("{not json").is_empty());
    }
}
