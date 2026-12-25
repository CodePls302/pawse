//! Everything that talks to somebody else: servers, their sync, torrents, lyrics and
//! scrobbling, on top of the `online` crate the desktop uses as well.
//!
//! Nothing here runs by itself. Work begins when the listener asks, when the app comes to
//! the front, or when the phone gets a network, and then it ends. See "Online" in `doc.md`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use i18n::{playlist_features_strings, playlist_import_strings, strings};
use music_library::{LibraryRepository, PlaylistSummary, StoredLyrics, lyrics_source};
use online::accounts::configured_servers;
use online::lyrics_fetch::{FetchGate, LyricsAccess};
use online::remote_media::RemoteMedia;
use online::remote_sync::{self, PlaylistRefreshOutcome};
use online::scrobbling::{self, Listener, captured_meta, love_meta, unix_now};
use online::servers::torrent::TorrentHost;
use online::servers::{RemoteConfig, RemoteError, RemoteServer, ServerKind};
use online::sync::{ServerSync, SyncEvent};
use scrobble::{Love, ScrobbleHandle, StatusEvent, TargetId};

use crate::accounts::Vault;
use crate::app::lock;
use crate::events;
use crate::library::Library;
use crate::player::Player;
use crate::prefs::Store;

/// Servers are read again at the start of the app if that was longer ago than this.
const SYNC_AGAIN_AFTER_SECS: u64 = 60 * 60;
/// Lyrics of a server are kept for this many tracks.
const SERVER_LYRICS: usize = 24;

/// What the phone is connected to, in the numbers `Online.java` has for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Link {
    None = 0,
    Metered = 1,
    Free = 2,
}

impl Link {
    pub fn from_code(code: i32) -> Self {
        match code {
            0 => Self::None,
            1 => Self::Metered,
            _ => Self::Free,
        }
    }
}

/// Whether to hold off, shared with everything that would otherwise try in vain.
#[derive(Clone)]
pub struct Connection {
    link: Arc<AtomicU8>,
    /// Why no torrent is touched for now.
    torrents: Arc<Mutex<Option<String>>>,
}

impl Default for Connection {
    /// Until the phone says otherwise there is a network: nobody asks it without a need.
    fn default() -> Self {
        Self {
            link: Arc::new(AtomicU8::new(Link::Free as u8)),
            torrents: Arc::default(),
        }
    }
}

impl Connection {
    pub fn link(&self) -> Link {
        Link::from_code(i32::from(self.link.load(Ordering::Relaxed)))
    }

    pub fn is_up(&self) -> bool {
        self.link() != Link::None
    }

    pub fn torrents_held(&self) -> Option<String> {
        lock(&self.torrents).clone()
    }
}

/// How a server is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Condition {
    Fine,
    Syncing,
    Covers(usize, usize),
    Failed(String),
}

struct ServerLyrics {
    track: i64,
    text: Option<String>,
    /// Nobody answered: worth another try when the page is opened again.
    failed: bool,
}

pub struct Network {
    pub media: RemoteMedia,
    pub vault: Vault,
    pub torrents: Arc<TorrentHost>,
    pub sync: ServerSync,
    pub connection: Connection,
    library: Arc<Library>,
    player: Arc<Player>,
    settings: Arc<Store>,
    conditions: Mutex<HashMap<String, Condition>>,
    /// Answers of imports the listener asked for, by server.
    pub notes: Mutex<HashMap<String, String>>,
    pub lyrics: LyricsAccess,
    /// Which tracks lyrics are being looked for, for whoever else does.
    pub lyrics_gate: Arc<FetchGate>,
    server_lyrics: Mutex<VecDeque<ServerLyrics>>,
    asking: Mutex<HashSet<i64>>,
    listener: OnceLock<Mutex<Listener>>,
    refused: Mutex<HashMap<TargetId, String>>,
    playlists_at: Mutex<Option<std::time::Instant>>,
    this: Weak<Self>,
}

pub fn describe(error: &RemoteError) -> String {
    let s = strings();
    match error {
        RemoteError::Auth => s.server_auth_failed.to_string(),
        RemoteError::Unreachable(reason) => s.server_unreachable(reason),
        RemoteError::NotSynced => s.server_not_synced.to_string(),
        RemoteError::Syncing => s.server_still_syncing.to_string(),
        RemoteError::Unsupported => s.server_unsupported.to_string(),
        RemoteError::NotFound(message) | RemoteError::Other(message) => message.clone(),
    }
}

/// Run `work` where waiting for a server is no trouble.
pub fn aside(work: impl FnOnce() + Send + 'static) {
    net_runtime::handle().spawn_blocking(work);
}

impl Network {
    pub fn new(
        library: Arc<Library>,
        player: Arc<Player>,
        settings: Arc<Store>,
        media: RemoteMedia,
        connection: Connection,
        private: &Path,
    ) -> Arc<Self> {
        let upload = settings.with(|s| s.torrent_upload);
        Arc::new_cyclic(|this: &Weak<Self>| {
            let (on_event, on_rescan) = (this.clone(), this.clone());
            let sync = ServerSync::new(
                library.shared_repo(),
                move |event| {
                    if let Some(network) = on_event.upgrade() {
                        network.on_sync(event);
                    }
                },
                move || {
                    if let Some(network) = on_rescan.upgrade() {
                        network.take_in();
                    }
                },
            );
            let lyrics_gate: Arc<FetchGate> = Arc::default();
            let gate = Arc::clone(&lyrics_gate);
            let lyrics = LyricsAccess::new(library.shared_repo(), gate, |_| {
                events::changed("lyrics");
            });
            Self {
                media,
                vault: Vault::new(private),
                torrents: online::connect::torrent_host(upload),
                sync: sync.keeping_unreachable(),
                connection,
                library,
                player,
                settings,
                conditions: Mutex::default(),
                notes: Mutex::default(),
                lyrics,
                lyrics_gate,
                server_lyrics: Mutex::default(),
                asking: Mutex::default(),
                listener: OnceLock::new(),
                refused: Mutex::default(),
                playlists_at: Mutex::default(),
                this: this.clone(),
            }
        })
    }

    fn repo(&self) -> Arc<dyn LibraryRepository> {
        self.library.shared_repo()
    }

    fn aside(&self, work: impl FnOnce(&Self) + Send + 'static) {
        let this = self.this.clone();
        aside(move || {
            if let Some(network) = this.upgrade() {
                work(&network);
            }
        });
    }

    /// The key to the accounts is there: set up the servers. `true` if there are any.
    pub fn unlock(&self) -> bool {
        self.vault.unlock();
        self.apply_cache_limit();
        let servers = self.servers();
        self.apply_torrents();
        self.reconcile();
        let now = unix_now();
        let old = self.vault.with(|accounts| {
            servers
                .iter()
                .filter(|server| {
                    let at = accounts.synced.get(&server.key()).copied().unwrap_or(0);
                    now.saturating_sub(at) > SYNC_AGAIN_AFTER_SECS
                })
                .cloned()
                .collect::<Vec<_>>()
        });
        if self.connection.is_up() && !old.is_empty() {
            self.sync.sync(old);
        }
        !servers.is_empty()
    }

    pub fn servers(&self) -> Vec<RemoteServer> {
        self.vault
            .with(|accounts| configured_servers(accounts.configured(), &self.torrents))
    }

    pub fn server(&self, key: &str) -> Option<RemoteServer> {
        self.servers().into_iter().find(|s| s.key() == key)
    }

    /// Bring the library's sources in line with the accounts.
    pub fn reconcile(&self) {
        let (configs, changed) = remote_sync::reconcile(&*self.repo(), &self.servers());
        self.media.set_servers(configs);
        if changed {
            self.take_in();
        }
        self.apply_scrobbling();
    }

    /// A server was added: list what it has.
    pub fn added(&self, key: &str) {
        self.reconcile();
        if let Some(server) = self.server(key) {
            self.sync.sync(vec![server]);
        }
        events::changed("servers");
    }

    pub fn remove(&self, key: &str) -> Result<(), String> {
        let Some(server) = self.server(key) else {
            return Ok(());
        };
        self.vault.change(|accounts| accounts.remove(&server))?;
        lock(&self.conditions).remove(key);
        self.reconcile();
        aside(move || server.config.client().forget());
        Ok(())
    }

    /// What a sync stored becomes part of the lists.
    pub fn take_in(&self) {
        let changed = self.library.take_in_servers();
        if let Err(error) = changed {
            log::error!("cannot list the servers' tracks: {error}");
            return;
        }
        if let Ok(known) = self.library.known_tracks() {
            self.player.queue().retain(|track| known.contains(&track));
        }
        events::library();
    }

    pub fn condition(&self, key: &str) -> Condition {
        let kept = lock(&self.conditions).get(key).cloned();
        kept.unwrap_or(Condition::Fine)
    }

    fn set_condition(&self, key: &str, condition: Condition) {
        lock(&self.conditions).insert(key.to_string(), condition);
        events::changed("servers");
    }

    fn on_sync(&self, event: SyncEvent) {
        match event {
            SyncEvent::Started { key } => self.set_condition(&key, Condition::Syncing),
            SyncEvent::Progress { key, done, total } => {
                self.set_condition(&key, Condition::Covers(done, total));
            }
            SyncEvent::Finished { key, outcome } => match outcome {
                Ok(_) => {
                    let at = unix_now();
                    let kept = self.vault.change(|accounts| {
                        accounts.synced.insert(key.clone(), at);
                    });
                    if let Err(error) = kept {
                        log::warn!("{error}");
                    }
                    self.set_condition(&key, Condition::Fine);
                    self.follow_playlists(Some(&key), false);
                }
                Err(error) => self.set_condition(&key, Condition::Failed(describe(&error))),
            },
            SyncEvent::Moved { config } => self.moved(&config),
            SyncEvent::StarsImported { key, outcome } => {
                let text = match outcome {
                    Ok((found, total)) => strings().scrobble_import_result(found, total),
                    Err(error) => describe(&error),
                };
                self.note(key, text);
            }
            SyncEvent::PlaylistsImported { key, outcome } => {
                let text = match outcome {
                    Ok(report) => playlist_import_strings().result(
                        report.playlists,
                        report.added,
                        report.found,
                        report.total,
                    ),
                    Err(error) => describe(&error),
                };
                self.note(key, text);
            }
            SyncEvent::PlaylistsTracked {
                manual, outcome, ..
            } => {
                let s = playlist_features_strings();
                match outcome {
                    Ok(report) if report.playlists_created + report.playlists_updated > 0 => {
                        events::say(&s.sync_summary(
                            report.playlists_created,
                            report.playlists_updated,
                            report.total_tracks,
                        ));
                    }
                    Ok(_) if manual => events::say(&s.sync_up_to_date),
                    Err(error) if manual => events::say(&describe(&error)),
                    Ok(_) | Err(_) => {}
                }
            }
            SyncEvent::PlaylistRefreshed { outcome, .. } => {
                let s = playlist_features_strings();
                events::say(&match outcome {
                    Ok(
                        PlaylistRefreshOutcome::Updated {
                            playlist_name,
                            track_count,
                        }
                        | PlaylistRefreshOutcome::FolderSynced {
                            playlist_name,
                            track_count,
                        },
                    ) => s.refresh_updated(&playlist_name, track_count),
                    Ok(PlaylistRefreshOutcome::NotFound { playlist_name }) => {
                        s.refresh_not_found(&playlist_name)
                    }
                    Err(error) => describe(&error),
                });
            }
            SyncEvent::LikesImported { .. } => {
                self.library.forget();
                events::library();
            }
            SyncEvent::PlaylistsChanged => events::library(),
            SyncEvent::PlaylistTracksChanged { playlist_id } => {
                if let Err(error) =
                    crate::commands::follow(&self.library, &self.player, playlist_id)
                {
                    log::warn!("{error}");
                }
            }
        }
    }

    fn note(&self, key: String, text: String) {
        lock(&self.notes).insert(key, text);
        events::changed("servers");
    }

    fn moved(&self, config: &RemoteConfig) {
        let mut found = false;
        let kept = self.vault.change(|accounts| found = accounts.moved(config));
        match kept {
            Ok(()) if found => self.reconcile(),
            Ok(()) => {}
            Err(error) => log::warn!("{error}"),
        }
    }

    // What the phone says about itself.

    pub fn set_link(&self, link: Link) {
        let before = Link::from_code(i32::from(
            self.connection.link.swap(link as u8, Ordering::Relaxed),
        ));
        if before == link {
            return;
        }
        self.apply_torrents();
        if link == Link::None {
            return;
        }
        self.player.nudge();
        self.catch_up();
        if let Some(listener) = self.listener.get() {
            lock(listener).handle().reconnected();
        }
    }

    /// The app came to the front: look after servers that were away, and playlists that are
    /// due.
    pub fn catch_up(&self) {
        if !self.connection.is_up() || !self.vault.is_open() {
            return;
        }
        let away: Vec<RemoteServer> = self
            .servers()
            .into_iter()
            .filter(|server| matches!(self.condition(&server.key()), Condition::Failed(_)))
            .collect();
        if !away.is_empty() {
            self.sync.sync_if_back(away);
        }
        let settings = self.settings.with(|s| s.playlist_sync.clone());
        if !settings.enabled || settings.sources.is_empty() {
            return;
        }
        let interval = Duration::from_secs(u64::from(settings.clamped_interval_minutes()) * 60);
        let due = {
            let mut last = lock(&self.playlists_at);
            // Every sync looks after the playlists too, so the clock starts with the app.
            let due = last.get_or_insert_with(std::time::Instant::now).elapsed() >= interval;
            if due {
                *last = Some(std::time::Instant::now());
            }
            due
        };
        if due {
            self.follow_playlists(None, false);
        }
    }

    /// Update the playlists of the chosen servers. `only` is one whose tracks are fresh.
    pub fn follow_playlists(&self, only: Option<&str>, manual: bool) {
        let settings = self.settings.with(|s| s.playlist_sync.clone());
        if !settings.enabled && !manual {
            return;
        }
        for server in self.servers() {
            let key = server.key();
            let wanted = only.is_none_or(|only| only == key);
            if wanted && server.kind().imports_playlists() && settings.sources.contains(&key) {
                self.sync
                    .sync_tracked_playlists(server, settings.scope, only.is_none(), manual);
            }
        }
    }

    pub fn refresh_playlist(&self, playlist: PlaylistSummary) {
        let mut servers = self.servers();
        servers.retain(|server| server.kind().imports_playlists());
        self.aside(move |network| network.sync.refresh_playlist(playlist, &servers));
    }

    // Settings.

    pub fn apply_cache_limit(&self) {
        let limit = self.settings.with(|s| s.network_cache_bytes());
        if self.media.set_cache_limit(limit) {
            let media = self.media.clone();
            aside(move || media.trim_cache());
        }
    }

    /// Torrents run when they are switched on, and on a metered network only if allowed.
    pub fn apply_torrents(&self) {
        let (on, metered, upload) = self
            .settings
            .with(|s| (s.torrents_enabled, s.torrents_metered, s.torrent_upload));
        self.torrents.set_upload(upload.engine());
        let reason = if !on {
            Some(strings().torrents_enable.to_string())
        } else if self.connection.link() == Link::Metered && !metered {
            Some(i18n::android_strings().torrents_wait.to_string())
        } else {
            None
        };
        lock(&self.connection.torrents).clone_from(&reason);
        self.torrents.hold(reason);
    }

    /// Lyrics from the internet were switched off: forget those that are there.
    pub fn apply_lyrics(&self) {
        if !self.settings.with(|s| s.lyrics_from_internet) {
            self.lyrics.void_fetches();
            let lyrics = self.lyrics.clone();
            aside(move || lyrics.delete_fetched());
        }
    }

    // Lyrics.

    /// The server's own words for a track, asked for in the background the first time.
    /// `fresh` when the page was just opened.
    pub fn server_lyrics(&self, id: i64, locator: &str, fresh: bool) -> Option<StoredLyrics> {
        let kept = {
            let mut kept = lock(&self.server_lyrics);
            if fresh {
                kept.retain(|lyrics| !(lyrics.failed && lyrics.track == id));
            }
            let own = kept.iter().find(|lyrics| lyrics.track == id);
            own.map(|lyrics| lyrics.text.clone())
        };
        if let Some(text) = kept {
            return text.map(|text| StoredLyrics {
                source: lyrics_source::SERVER.to_string(),
                text,
                not_found: false,
            });
        }
        if !self.connection.is_up() || !lock(&self.asking).insert(id) {
            return None;
        }
        let locator = locator.to_string();
        self.aside(move |network| {
            let found = network.media.lyrics(&locator);
            lock(&network.asking).remove(&id);
            let failed = found.is_err();
            let text = found
                .inspect_err(|error| log::warn!("lyrics from the server: {}", describe(error)))
                .ok()
                .flatten()
                .map(|found| lyrics::to_lrc(&found));
            let mut kept = lock(&network.server_lyrics);
            kept.truncate(SERVER_LYRICS - 1);
            kept.push_front(ServerLyrics {
                track: id,
                text,
                failed,
            });
            drop(kept);
            events::changed("lyrics");
        });
        None
    }

    pub fn is_asking(&self, id: i64) -> bool {
        lock(&self.asking).contains(&id)
    }

    pub fn is_searching(&self, id: i64) -> bool {
        self.lyrics.is_searching(id)
    }

    /// Look for lyrics on the internet. `false` if that is under way already.
    pub fn search_lyrics(&self, id: i64) -> bool {
        let Some(track) = self.library.find(id).map(|listed| listed.track) else {
            return false;
        };
        let access = self.lyrics.clone();
        let Some(searching) = access.begin_search(id) else {
            return false;
        };
        let epoch = access.fetch_epoch();
        let seconds = track
            .duration_ms
            .and_then(|ms| u64::try_from(ms / 1000).ok());
        aside(move || {
            let stored = access.look_up(id, track.title, track.album_id, seconds, epoch);
            drop(searching);
            if !stored {
                events::changed("lyrics_failed");
            }
        });
        true
    }

    // The listening history and what is sent of it.

    fn listener(&self) -> &Mutex<Listener> {
        self.listener.get_or_init(|| {
            let (sender, answers) = flume::unbounded();
            let settings = self.vault.with(|accounts| accounts.scrobble.clone());
            let repo = self.repo();
            let targets = scrobbling::targets(&settings, self.servers(), &repo);
            let active = !targets.is_empty();
            let handle = ScrobbleHandle::spawn(
                Arc::new(online::scrobble_store::LibraryScrobbleStore::new(repo)),
                targets,
                scrobbling::rewriter(&settings.rewrite),
                sender,
            );
            let this = self.this.clone();
            let watcher = std::thread::Builder::new()
                .name("scrobble-status".into())
                .spawn(move || {
                    for answer in answers {
                        let Some(network) = this.upgrade() else {
                            return;
                        };
                        network.refused(answer);
                    }
                });
            if let Err(error) = watcher {
                log::warn!("{error}");
            }
            Mutex::new(Listener::new(
                handle,
                active,
                settings.first_artist_only,
                |write| write(),
            ))
        })
    }

    fn refused(&self, answer: StatusEvent) {
        let (StatusEvent::AuthFailed { target, message }
        | StatusEvent::Rejected { target, message }) = &answer;
        let before = lock(&self.refused).insert(*target, message.clone());
        if before.as_ref() != Some(message) {
            events::say(&format!("{}: {message}", self.target_name(*target)));
            events::changed("scrobbling");
        }
    }

    /// What the server of a library source is called.
    pub fn name_of(&self, source: i64) -> Option<String> {
        let ids = remote_sync::source_ids(&*self.repo());
        let mut servers = self.servers().into_iter();
        let server = servers.find(|server| ids.get(&server.key()).copied() == Some(source))?;
        Some(format!("{} ({})", server.name, server.kind().title()))
    }

    fn target_name(&self, target: TargetId) -> String {
        match target {
            TargetId::Lastfm => "Last.fm".into(),
            TargetId::Librefm => "Libre.fm".into(),
            TargetId::ListenBrainz => "ListenBrainz".into(),
            TargetId::CsvLog => strings().scrobble_csv.to_string(),
            TargetId::Server(source) => self.name_of(source).unwrap_or_else(|| "Server".into()),
        }
    }

    pub fn refusal(&self, target: TargetId) -> Option<String> {
        lock(&self.refused).get(&target).cloned()
    }

    pub fn apply_scrobbling(&self) {
        let Some(listener) = self.listener.get() else {
            return; // It is set up with these settings once something plays.
        };
        let settings = self.vault.with(|accounts| accounts.scrobble.clone());
        let targets = scrobbling::targets(&settings, self.servers(), &self.repo());
        lock(&self.refused).clear();
        let mut listener = lock(listener);
        listener.active = !targets.is_empty();
        listener.first_artist_only = settings.first_artist_only;
        listener.handle().configure(targets);
        listener
            .handle()
            .set_rewriter(scrobbling::rewriter(&settings.rewrite));
    }

    /// `track` is next, and is listened to while [`Self::hearing`].
    pub fn heard(&self, track: i64) {
        let mut listener = lock(self.listener());
        let Some(listed) = self.library.find(track) else {
            listener.ended();
            return;
        };
        let length = listed.track.duration_ms.unwrap_or(0);
        let length = Duration::from_millis(u64::try_from(length).unwrap_or(0));
        let mut meta = captured_meta(&*self.repo(), &listed.track, listener.first_artist_only);
        if track < 0 {
            // From another app: known by its tags only.
            meta.track_id = None;
            meta.artist = listed.artists;
            meta.album = Some(listed.album).filter(|album| !album.is_empty());
        }
        listener.loaded(Some(meta), length, false);
    }

    pub fn hearing(&self, on: bool) {
        let Some(listener) = self.listener.get() else {
            return;
        };
        let mut listener = lock(listener);
        if on {
            listener.playing();
        } else {
            listener.paused();
        }
    }

    pub fn heard_all(&self) {
        if let Some(listener) = self.listener.get() {
            lock(listener).ended();
        }
    }

    /// Pass a like on to the services that take them.
    pub fn love(&self, track: i64, on: bool) {
        self.aside(move |network| {
            let listener = network.listener();
            let (active, first_only, handle) = {
                let listener = lock(listener);
                let handle = listener.handle().clone();
                (listener.active, listener.first_artist_only, handle)
            };
            if !active {
                return;
            }
            let Some((artist, title)) = love_meta(&*network.repo(), track, first_only) else {
                return;
            };
            if !artist.is_empty() && !title.is_empty() {
                handle.love(Love {
                    track_id: Some(track),
                    artist,
                    title,
                    loved: on,
                    at: unix_now(),
                });
            }
        });
    }

    /// Whether a server that sends its music unencrypted was typed in as one.
    pub fn is_open_text(server: &RemoteServer) -> bool {
        match &server.config {
            RemoteConfig::Dlna(_) => true,
            config => config
                .web_url()
                .is_some_and(|url| url.to_ascii_lowercase().starts_with("http://")),
        }
    }

    pub fn has_kind(&self, wanted: impl Fn(ServerKind) -> bool) -> bool {
        self.servers().iter().any(|server| wanted(server.kind()))
    }
}
