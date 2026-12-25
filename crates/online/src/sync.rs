use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use music_library::{LibraryRepository, PlaylistSummary, RemoteSyncReport};

use crate::remote_sync::{self, PlaylistImport, PlaylistRefreshOutcome, PlaylistSyncReport};
use crate::servers::{PlaylistScope, RemoteConfig, RemoteError, RemoteServer};

#[derive(Clone, Debug)]
pub enum SyncEvent {
    Started {
        key: String,
    },
    Progress {
        key: String,
        done: usize,
        total: usize,
    },
    Moved {
        config: RemoteConfig,
    },
    Finished {
        key: String,
        outcome: Result<RemoteSyncReport, RemoteError>,
    },
    StarsImported {
        key: String,
        outcome: Result<(usize, usize), RemoteError>,
    },
    LikesImported {
        track_ids: Arc<Vec<i64>>,
    },
    PlaylistsImported {
        key: String,
        outcome: Result<PlaylistImport, RemoteError>,
    },
    PlaylistsTracked {
        key: String,
        manual: bool,
        outcome: Result<PlaylistSyncReport, RemoteError>,
    },
    PlaylistRefreshed {
        playlist_id: i64,
        outcome: Result<PlaylistRefreshOutcome, RemoteError>,
    },
    PlaylistsChanged,
    PlaylistTracksChanged {
        playlist_id: i64,
    },
}

type Events = Arc<dyn Fn(SyncEvent) + Send + Sync>;
type Rescan = Arc<dyn Fn() + Send + Sync>;

struct Claim<'a>(&'a Mutex<HashSet<String>>, String);

impl<'a> Claim<'a> {
    fn try_acquire(set: &'a Mutex<HashSet<String>>, key: String) -> Option<Self> {
        set.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(key.clone())
            .then(|| Self(set, key))
    }
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.1);
    }
}

#[derive(Default)]
struct SyncState {
    running: AtomicBool,
    queued: Mutex<Vec<(RemoteServer, bool)>>,
    torrents: Mutex<HashSet<String>>,
    active: Mutex<HashSet<String>>,
    playlist_imports: Mutex<()>,
}

/// Runs syncs in the background, one server at a time (torrents side by side), and tells the
/// app what happened. `rescan` puts what a sync stored into the catalogue.
#[derive(Clone)]
pub struct ServerSync {
    state: Arc<SyncState>,
    repo: Arc<dyn LibraryRepository>,
    events: Events,
    rescan: Rescan,
    keep_unreachable: bool,
}

impl ServerSync {
    pub fn new(
        repo: Arc<dyn LibraryRepository>,
        events: impl Fn(SyncEvent) + Send + Sync + 'static,
        rescan: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self {
            state: Arc::default(),
            repo,
            events: Arc::new(events),
            rescan: Arc::new(rescan),
            keep_unreachable: false,
        }
    }

    /// A server that does not answer keeps its tracks in the library, for what is cached of
    /// them. A phone is out of reach of a home server for most of the day.
    pub fn keeping_unreachable(self) -> Self {
        Self {
            keep_unreachable: true,
            ..self
        }
    }

    fn sync_server(
        repo: &dyn LibraryRepository,
        source_id: i64,
        config: &RemoteConfig,
        keep: bool,
    ) -> remote_sync::SyncOutcome {
        let mut outcome = remote_sync::sync_server(repo, source_id, config);
        if keep && outcome.result.is_err() {
            outcome.changed = !show_again(repo, source_id);
        }
        outcome
    }

    /// Playlist imports write the same rows, whether they come from a server or from files.
    pub fn one_import_at_a_time<T>(&self, import: impl FnOnce() -> T) -> T {
        let _one_at_a_time = self
            .state
            .playlist_imports
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        import()
    }

    pub fn syncing(&self) -> HashSet<String> {
        self.state.active.lock().unwrap().clone()
    }

    pub fn sync(&self, servers: Vec<RemoteServer>) {
        self.enqueue(servers, false);
    }

    fn enqueue(&self, servers: Vec<RemoteServer>, probe: bool) {
        let (torrents, servers): (Vec<_>, Vec<_>) = servers
            .into_iter()
            .partition(|server| server.kind().syncs_alone());
        for torrent in torrents {
            self.sync_torrent(torrent, probe);
        }
        if servers.is_empty() {
            return;
        }
        {
            let mut queued = self.state.queued.lock().unwrap();
            for server in servers {
                if probe
                    && queued
                        .iter()
                        .any(|(existing, _)| existing.key() == server.key())
                {
                    continue;
                }
                queued.retain(|(existing, _)| existing.key() != server.key());
                queued.push((server, probe));
            }
        }
        if self.state.running.swap(true, Ordering::AcqRel) {
            return;
        }
        let repo = self.repo.clone();
        let events = self.events.clone();
        let rescan = self.rescan.clone();
        let state = self.state.clone();
        let keep = self.keep_unreachable;
        net_runtime::handle().spawn_blocking(move || {
            let mut changed = false;
            loop {
                let batch = std::mem::take(&mut *state.queued.lock().unwrap());
                if batch.is_empty() {
                    state.running.store(false, Ordering::Release);
                    let late = !state.queued.lock().unwrap().is_empty();
                    if late && !state.running.swap(true, Ordering::AcqRel) {
                        continue;
                    }
                    break;
                }
                for (server, probe) in batch {
                    changed |=
                        Self::sync_one(&*repo, &*events, &state, &server, probe, &*rescan, keep);
                }
            }
            if changed {
                rescan();
            }
        });
    }

    fn sync_torrent(&self, server: RemoteServer, probe: bool) {
        let key = server.key();
        if !self.state.torrents.lock().unwrap().insert(key.clone()) {
            return;
        }
        let repo = self.repo.clone();
        let events = self.events.clone();
        let rescan = self.rescan.clone();
        let state = self.state.clone();
        let keep = self.keep_unreachable;
        net_runtime::handle().spawn_blocking(move || {
            let claim = Claim(&state.torrents, key);
            let changed = Self::sync_one(&*repo, &*events, &state, &server, probe, &*rescan, keep);
            drop(claim);
            if changed {
                rescan();
            }
        });
    }

    fn sync_one(
        repo: &dyn LibraryRepository,
        events: &dyn Fn(SyncEvent),
        state: &SyncState,
        server: &RemoteServer,
        probe: bool,
        rescan: &dyn Fn(),
        keep: bool,
    ) -> bool {
        let key = server.key();
        let Some(&source_id) = remote_sync::source_ids(repo).get(&key) else {
            return false;
        };
        if probe && server.config.client().ping().is_err() {
            return false;
        }
        let Some(claim) = Claim::try_acquire(&state.active, key.clone()) else {
            return false;
        };
        events(SyncEvent::Started { key: key.clone() });
        let mut outcome = Self::sync_server(repo, source_id, &server.config, keep);
        match &outcome.result {
            Ok(report) => log::info!(
                "{} {}: {} songs, {} new, {} matched, {} gone, {} updated",
                server.kind().title(),
                server.uri,
                report.total,
                report.added,
                report.adopted,
                report.retired,
                report.updated
            ),
            Err(e) => {
                log::warn!(
                    "{} {} sync failed: {e:?}",
                    server.kind().title(),
                    server.uri
                )
            }
        }
        let mut changed = outcome.changed;
        if let Some(covers) = outcome.covers.take() {
            if changed {
                rescan();
            }
            let progress = |done, total| {
                events(SyncEvent::Progress {
                    key: key.clone(),
                    done,
                    total,
                });
            };
            changed = remote_sync::fetch_covers(repo, covers, &progress);
        }
        drop(claim);
        if let Some(config) = outcome.moved {
            events(SyncEvent::Moved { config });
        }
        events(SyncEvent::Finished {
            key,
            outcome: outcome.result,
        });
        changed
    }

    pub fn sync_offline(&self, servers: Vec<RemoteServer>) {
        self.sync_if_back(remote_sync::offline_servers(
            &self.repo.sources().unwrap_or_default(),
            servers,
        ));
    }

    /// Syncs those of `servers` that answer, unless a sync is running.
    pub fn sync_if_back(&self, servers: Vec<RemoteServer>) {
        if !self.state.running.load(Ordering::Acquire) {
            self.enqueue(servers, true);
        }
    }

    pub fn import_stars(&self, server: RemoteServer) {
        let repo = self.repo.clone();
        let events = self.events.clone();
        net_runtime::handle().spawn_blocking(move || {
            let outcome = synced_source(&*repo, &server)
                .and_then(|source_id| remote_sync::import_stars(&*repo, source_id, &server.config));
            let outcome = outcome.and_then(|(items, total)| {
                repo.like_many(&items)?;
                let found = items.len();
                events(SyncEvent::LikesImported {
                    track_ids: Arc::new(items),
                });
                Ok((found, total))
            });
            events(SyncEvent::StarsImported {
                key: server.key(),
                outcome,
            });
        });
    }

    pub fn import_playlists(&self, server: RemoteServer, scope: PlaylistScope) {
        let repo = self.repo.clone();
        let events = self.events.clone();
        let state = self.state.clone();
        net_runtime::handle().spawn_blocking(move || {
            let outcome = import_playlists_unless_syncing(&*repo, &state, &server, scope);
            events(SyncEvent::PlaylistsChanged);
            let outcome = outcome.map(|(report, touched)| {
                for playlist_id in touched {
                    events(SyncEvent::PlaylistTracksChanged { playlist_id });
                }
                report
            });
            events(SyncEvent::PlaylistsImported {
                key: server.key(),
                outcome,
            });
        });
    }

    /// Sync tracked playlists for one server. When `sync_catalog_first` is true,
    /// refreshes the server's catalog before syncing its playlists so newly added
    /// songs are discovered without re-entering `RemoteSyncFinished`.
    pub fn sync_tracked_playlists(
        &self,
        server: RemoteServer,
        scope: PlaylistScope,
        sync_catalog_first: bool,
        manual: bool,
    ) {
        let repo = self.repo.clone();
        let events = self.events.clone();
        let state = self.state.clone();
        let rescan = self.rescan.clone();
        let keep = self.keep_unreachable;
        net_runtime::handle().spawn_blocking(move || {
            let key = server.key();
            let Some(&source_id) = remote_sync::source_ids(&*repo).get(&key) else {
                if manual {
                    events(SyncEvent::PlaylistsTracked {
                        key,
                        manual,
                        outcome: Err(RemoteError::NotSynced),
                    });
                }
                return;
            };
            let Some(claim) = Claim::try_acquire(&state.active, key.clone()) else {
                if manual {
                    events(SyncEvent::PlaylistsTracked {
                        key,
                        manual,
                        outcome: Err(RemoteError::Syncing),
                    });
                }
                return;
            };
            let mut catalog_changed = false;
            if sync_catalog_first {
                let mut sync_out = Self::sync_server(&*repo, source_id, &server.config, keep);
                if let Some(config) = sync_out.moved {
                    events(SyncEvent::Moved { config });
                }
                if let Err(err) = sync_out.result {
                    log::warn!("Tracked playlists: catalog sync for {key} failed: {err:?}");
                    drop(claim);
                    events(SyncEvent::PlaylistsTracked {
                        key,
                        manual,
                        outcome: Err(err),
                    });
                    return;
                }
                catalog_changed |= sync_out.changed;
                if let Some(covers) = sync_out.covers.take() {
                    catalog_changed |= remote_sync::fetch_covers(&*repo, covers, &|_, _| {});
                }
            }
            let outcome = server.config.client().playlists(scope).and_then(|remote| {
                let _one_at_a_time = state
                    .playlist_imports
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                Ok(remote_sync::sync_tracked_playlists(
                    &*repo, source_id, remote,
                )?)
            });
            drop(claim);
            let outcome = match outcome {
                Ok((report, touched)) => {
                    if !touched.is_empty() {
                        events(SyncEvent::PlaylistsChanged);
                        for playlist_id in touched {
                            events(SyncEvent::PlaylistTracksChanged { playlist_id });
                        }
                    }
                    Ok(report)
                }
                Err(err) => {
                    log::warn!("Tracked playlists: syncing playlists for {key} failed: {err:?}");
                    Err(err)
                }
            };
            if catalog_changed {
                rescan();
            }
            events(SyncEvent::PlaylistsTracked {
                key,
                manual,
                outcome,
            });
        });
    }

    /// Blocking. Syncs a playlist linked to a server with that server, or looks for a list
    /// of the same name on `candidates`.
    pub fn refresh_playlist(&self, summary: PlaylistSummary, candidate_servers: &[RemoteServer]) {
        let playlist_id = summary.id;
        let playlist_name = summary.name;
        let claim_server = |key: &str| {
            Claim::try_acquire(&self.state.active, key.to_string()).ok_or(RemoteError::Syncing)
        };
        let on_moved = |config| {
            (self.events)(SyncEvent::Moved { config });
        };

        let result =
            if let (Some(source_id), Some(remote_id)) = (summary.source_id, summary.remote_id) {
                let ids = remote_sync::source_ids(&*self.repo);
                let linked_server = candidate_servers
                    .iter()
                    .find(|s| ids.get(&s.key()).copied() == Some(source_id));
                match linked_server {
                    Some(server) => remote_sync::refresh_linked_playlist(
                        &*self.repo,
                        remote_sync::LinkedPlaylist {
                            id: playlist_id,
                            name: playlist_name,
                            source_id,
                            remote_id: &remote_id,
                        },
                        server,
                        claim_server,
                        on_moved,
                    ),
                    None => Err(RemoteError::NotSynced),
                }
            } else {
                remote_sync::refresh_unlinked_playlist(
                    &*self.repo,
                    playlist_id,
                    playlist_name,
                    candidate_servers,
                    claim_server,
                    on_moved,
                )
            };

        match result {
            Ok((outcome, catalog_changed)) => {
                if matches!(outcome, remote_sync::PlaylistRefreshOutcome::Updated { .. }) {
                    (self.events)(SyncEvent::PlaylistsChanged);
                    (self.events)(SyncEvent::PlaylistTracksChanged { playlist_id });
                }
                if catalog_changed {
                    (self.rescan)();
                }
                (self.events)(SyncEvent::PlaylistRefreshed {
                    playlist_id,
                    outcome: Ok(outcome),
                });
            }
            Err(err) => {
                if self.keep_unreachable {
                    for source_id in remote_sync::source_ids(&*self.repo).into_values() {
                        show_again(&*self.repo, source_id);
                    }
                }
                (self.events)(SyncEvent::PlaylistRefreshed {
                    playlist_id,
                    outcome: Err(err),
                });
            }
        }
    }
}

fn show_again(repo: &dyn LibraryRepository, source_id: i64) -> bool {
    repo.set_source_available(source_id, true)
        .inspect_err(|error| log::error!("cannot keep source {source_id}: {error}"))
        .is_ok()
}

fn synced_source(repo: &dyn LibraryRepository, server: &RemoteServer) -> Result<i64, RemoteError> {
    remote_sync::source_ids(repo)
        .get(&server.key())
        .copied()
        .ok_or(RemoteError::NotSynced)
}

fn import_playlists_unless_syncing(
    repo: &dyn LibraryRepository,
    state: &SyncState,
    server: &RemoteServer,
    scope: PlaylistScope,
) -> Result<(remote_sync::PlaylistImport, Vec<i64>), RemoteError> {
    let _one_at_a_time = state
        .playlist_imports
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if state
        .active
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains(&server.key())
    {
        return Err(RemoteError::Syncing);
    }
    synced_source(repo, server)
        .and_then(|source_id| remote_sync::import_playlists(repo, source_id, &server.config, scope))
}

#[cfg(test)]
mod tests {
    use music_library::SqliteLibrary;

    use super::*;

    #[test]
    fn a_playlist_import_is_refused_until_the_server_is_synced_and_while_it_syncs() {
        let dir = tempfile::tempdir().unwrap();
        let repo = SqliteLibrary::open_at(dir.path().join("library.db")).unwrap();
        let url = "http://127.0.0.1:9";
        let server = RemoteServer {
            uri: format!("me@{url}"),
            name: url.to_string(),
            config: RemoteConfig::Subsonic(subsonic::Config {
                url: url.to_string(),
                username: "me".into(),
                password: "pw".into(),
            }),
        };
        let state = SyncState::default();
        let import = || import_playlists_unless_syncing(&repo, &state, &server, PlaylistScope::All);

        assert_eq!(import(), Err(RemoteError::NotSynced));

        remote_sync::reconcile(&repo, std::slice::from_ref(&server));
        state.active.lock().unwrap().insert(server.key());
        assert_eq!(import(), Err(RemoteError::Syncing));
        assert!(repo.playlists().unwrap().is_empty());
    }

    /// Whether the source is still shown after a sync that found nobody.
    #[rstest::rstest]
    #[case(true)]
    #[case(false)]
    fn a_server_that_does_not_answer_stays_only_where_that_is_wanted(#[case] keep: bool) {
        let dir = tempfile::tempdir().unwrap();
        let repo = SqliteLibrary::open_at(dir.path().join("library.db")).unwrap();
        let config = RemoteConfig::Subsonic(subsonic::Config {
            url: "http://127.0.0.1:9".into(),
            username: "me".into(),
            password: "pw".into(),
        });
        let server = RemoteServer {
            uri: "me@http://127.0.0.1:9".into(),
            name: "nas".into(),
            config: config.clone(),
        };
        remote_sync::reconcile(&repo, std::slice::from_ref(&server));
        let id = remote_sync::source_ids(&repo)[&server.key()];
        repo.set_source_available(id, true).unwrap();
        let outcome = ServerSync::sync_server(&repo, id, &config, keep);
        assert!(outcome.result.is_err());
        assert_eq!(outcome.changed, !keep);
        let source = repo.sources().unwrap().into_iter().find(|s| s.id == id);
        assert_eq!(source.unwrap().available, keep);
    }

    #[test]
    fn active_claim_prevents_overlapping_claims_and_preserves_first_holder() {
        let state = SyncState::default();
        let key = "subsonic:me@http://nas".to_string();

        let first = Claim::try_acquire(&state.active, key.clone());
        assert!(first.is_some());
        assert!(state.active.lock().unwrap().contains(&key));

        // A second caller cannot acquire the same key and dropping its None
        // result must leave the first caller's claim intact.
        let second = Claim::try_acquire(&state.active, key.clone());
        assert!(second.is_none());
        drop(second);
        assert!(state.active.lock().unwrap().contains(&key));

        // Different server keys can be claimed concurrently.
        let other_key = "jellyfin:me@http://jf".to_string();
        let other = Claim::try_acquire(&state.active, other_key.clone());
        assert!(other.is_some());

        drop(first);
        assert!(!state.active.lock().unwrap().contains(&key));
        assert!(state.active.lock().unwrap().contains(&other_key));
        assert!(Claim::try_acquire(&state.active, key).is_some());
    }
}
