use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use music_library::RemoteSong;

use super::matching::{self, Wanted};
use super::youtube_music::{CONTENT_TYPE, SUFFIX};
use super::{
    PlaylistScope, RemoteError, RemotePlaylist, ServerClient, map_bounded, real_album, real_artist,
};

pub const WEB_URL: &str = "https://open.spotify.com/collection/tracks";
const MATCHES_VERSION: u32 = 1;
const SYNC_WORKERS: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpotifyConfig {
    pub api: spotify::Config,
    pub youtube: youtube_music::Config,
    pub matches: PathBuf,
}

pub fn account_dir(user_id: &str) -> PathBuf {
    let safe: String = user_id
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() {
                char::from(byte).to_string()
            } else {
                format!("_{byte:02x}")
            }
        })
        .collect();
    dirs::data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("pawse")
        .join("spotify")
        .join(safe)
}

pub fn token_file(user_id: &str) -> PathBuf {
    account_dir(user_id).join("token.json")
}

pub fn matches_file(user_id: &str) -> PathBuf {
    account_dir(user_id).join("matches.json")
}

pub struct Spotify {
    api: spotify::Client,
    youtube: youtube_music::Client,
    matches: Arc<MatchStore>,
    user_id: String,
    token_file: PathBuf,
}

impl Spotify {
    pub fn new(config: &SpotifyConfig) -> Self {
        Self {
            api: spotify::Client::new(&config.api),
            youtube: youtube_music::Client::new(&config.youtube),
            matches: MatchStore::open(&config.matches),
            user_id: config.api.user_id.clone(),
            token_file: config.api.token_file.clone(),
        }
    }

    fn video_for(&self, track_id: &str, failed: Option<&str>) -> Result<String, RemoteError> {
        if let Some(video) = self.matches.video(track_id)
            && Some(video.as_str()) != failed
        {
            return Ok(video);
        }
        let guard = self.matches.track_lock(track_id);
        let _resolving = guard.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(video) = self.matches.video(track_id)
            && Some(video.as_str()) != failed
        {
            return Ok(video);
        }
        let wanted = self.matches.wanted(track_id).ok_or_else(|| {
            RemoteError::Other("this Spotify track is not synced yet; sync Spotify again".into())
        })?;
        let video = find_video(&self.youtube, &wanted, failed)?.ok_or_else(|| {
            RemoteError::NotFound(format!("“{}” was not found on YouTube Music", wanted.title))
        })?;
        log::info!("spotify: {track_id} plays as YouTube video {video}");
        self.matches.set_video(track_id, &video);
        Ok(video)
    }
}

fn find_video(
    youtube: &youtube_music::Client,
    wanted: &Wanted,
    failed: Option<&str>,
) -> Result<Option<String>, RemoteError> {
    let query = matching::query(wanted);
    let usable = |mut found: Vec<youtube_music::Track>| {
        found.retain(|track| Some(track.video_id.as_str()) != failed);
        found
    };
    let songs = usable(
        youtube
            .search_songs(&query)
            .map_err(super::youtube_music::error)?,
    );
    if let Some(found) = matching::best(wanted, &songs) {
        return Ok(Some(found.video_id.clone()));
    }
    let anything = usable(
        youtube
            .search(&query)
            .map_err(super::youtube_music::error)?,
    );
    if let Some(found) = matching::best(wanted, &anything) {
        return Ok(Some(found.video_id.clone()));
    }
    if let Some(isrc) = wanted
        .isrc
        .as_deref()
        .filter(|isrc| !isrc.trim().is_empty())
    {
        let by_isrc = usable(
            youtube
                .search(&format!("\"{}\"", isrc.trim()))
                .map_err(super::youtube_music::error)?,
        );
        if let Some(found) = matching::best(wanted, &by_isrc) {
            return Ok(Some(found.video_id.clone()));
        }
    }
    Ok(None)
}

pub fn error(error: spotify::Error) -> RemoteError {
    match error {
        spotify::Error::Auth => RemoteError::Auth,
        spotify::Error::Transient(message) => RemoteError::Unreachable(message),
        spotify::Error::NotFound(message) => RemoteError::NotFound(message),
        spotify::Error::Forbidden(message) | spotify::Error::Server(message) => {
            RemoteError::Other(message)
        }
    }
}

fn readable(
    result: Result<Vec<spotify::Track>, spotify::Error>,
    id: &str,
) -> Result<Option<Vec<spotify::Track>>, RemoteError> {
    match result {
        Ok(tracks) => Ok(Some(tracks)),
        Err(spotify::Error::Forbidden(message) | spotify::Error::NotFound(message)) => {
            log::info!("spotify: playlist {id} cannot be read: {message}");
            Ok(None)
        }
        Err(e) => Err(error(e)),
    }
}

impl ServerClient for Spotify {
    fn ping(&self) -> Result<(), RemoteError> {
        self.api.ping().map_err(error)
    }

    fn songs(&self) -> Result<Vec<RemoteSong>, RemoteError> {
        let (liked, albums, playlists) = std::thread::scope(|scope| {
            let liked = scope.spawn(|| self.api.liked_tracks().map_err(error));
            let albums = scope.spawn(|| self.api.saved_album_tracks().map_err(error));
            let playlists = self.api.playlists().map_err(error);
            (
                liked.join().unwrap_or_else(|_| {
                    Err(RemoteError::Other("liked tracks worker panicked".into()))
                }),
                albums.join().unwrap_or_else(|_| {
                    Err(RemoteError::Other("saved albums worker panicked".into()))
                }),
                playlists,
            )
        });
        let liked = liked?;
        let albums = albums?;
        let playlists: Vec<spotify::Playlist> = playlists?
            .into_iter()
            .filter(|playlist| readable_playlist(playlist, &self.user_id))
            .collect();
        let playlist_tracks = map_bounded(&playlists, SYNC_WORKERS, |playlist| {
            readable(self.api.playlist_tracks(&playlist.id), &playlist.id)
        })?;

        let mut seen = HashSet::new();
        let mut tracks = Vec::new();
        let mut keep = |list: Vec<spotify::Track>| {
            for track in list {
                if seen.insert(track.id.clone()) {
                    tracks.push(track);
                }
            }
        };
        keep(liked);
        keep(albums);
        for list in playlist_tracks.into_iter().flatten() {
            keep(list);
        }
        self.matches.remember(tracks.iter().map(|track| {
            (
                track.id.clone(),
                Wanted {
                    title: track.name.clone(),
                    artists: track.artists.clone(),
                    album: track.album.clone(),
                    duration_ms: track.duration_ms,
                    isrc: track.isrc.clone(),
                },
            )
        }));
        Ok(tracks.into_iter().map(song).collect())
    }

    fn favorite_keys(&self) -> Result<Vec<String>, RemoteError> {
        Ok(self
            .api
            .liked_tracks()
            .map_err(error)?
            .into_iter()
            .map(|track| track.id)
            .collect())
    }

    fn cover_art(&self, key: &str, _max_size: u32) -> Result<Vec<u8>, RemoteError> {
        self.api.image(key).map_err(error)
    }

    fn fetch_range(
        &self,
        key: &str,
        start: u64,
        end: Option<u64>,
    ) -> Result<server_http::RangeBody, RemoteError> {
        let video = self.video_for(key, None)?;
        match super::youtube_music::fetch_range(&video, self.youtube.jar(), start, end) {
            Err(RemoteError::NotFound(message)) => {
                log::info!(
                    "spotify: YouTube video {video} for {key} is gone ({message}); matching again"
                );
                self.matches.clear_video(key, &video);
                let other = self.video_for(key, Some(&video))?;
                super::youtube_music::fetch_range(&other, self.youtube.jar(), start, end)
            }
            other => other,
        }
    }

    fn set_favorite(&self, key: &str, favorite: bool) -> Result<(), RemoteError> {
        self.api.set_saved(key, favorite).map_err(error)
    }

    fn playlists(&self, scope: PlaylistScope) -> Result<Vec<RemotePlaylist>, RemoteError> {
        let listed: Vec<spotify::Playlist> = self
            .api
            .playlists()
            .map_err(error)?
            .into_iter()
            .filter(|playlist| {
                scope != PlaylistScope::Mine || readable_playlist(playlist, &self.user_id)
            })
            .collect();
        let fetched = map_bounded(&listed, SYNC_WORKERS, |playlist| {
            Ok::<_, RemoteError>(
                readable(self.api.playlist_tracks(&playlist.id), &playlist.id)?.map(|list| {
                    RemotePlaylist {
                        id: playlist.id.clone(),
                        name: playlist.name.clone(),
                        keys: list.into_iter().map(|track| track.id).collect(),
                    }
                }),
            )
        })?;
        Ok(fetched.into_iter().flatten().collect())
    }

    fn playlist_tracks(&self, playlist_id: &str) -> Result<Vec<String>, RemoteError> {
        Ok(self
            .api
            .playlist_tracks(playlist_id)
            .map_err(error)?
            .into_iter()
            .map(|track| track.id)
            .collect())
    }

    fn forget(&self) {
        spotify::forget(&self.token_file);
        self.matches.forget();
    }
}

fn readable_playlist(playlist: &spotify::Playlist, user_id: &str) -> bool {
    playlist.collaborative || playlist.owner_id.as_deref() == Some(user_id)
}

fn song(track: spotify::Track) -> RemoteSong {
    let artists: Vec<String> = track
        .artists
        .into_iter()
        .filter_map(|name| real_artist(Some(name)))
        .collect();
    let album_artist = track
        .album_artists
        .into_iter()
        .find_map(|name| real_artist(Some(name)));
    RemoteSong {
        key: track.id,
        title: track.name,
        artist: artists.first().cloned().or_else(|| album_artist.clone()),
        artist_aliases: artists.iter().skip(1).cloned().collect(),
        album: real_album(track.album),
        album_artist,
        track_number: super::real_track_number(track.track_number),
        disc_number: track.disc_number,
        year: track.year,
        genre: None,
        duration_ms: track.duration_ms.and_then(|ms| i64::try_from(ms).ok()),
        size: None,
        suffix: Some(SUFFIX.to_string()),
        content_type: Some(CONTENT_TYPE.to_string()),
        bitrate_kbps: None,
        cover_key: track.image_url,
        cover_hash: None,
        start_offset_ms: None,
        gain_db: None,
    }
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
struct Entry {
    #[serde(flatten)]
    wanted: Wanted,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    video: Option<String>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct Matches {
    version: u32,
    tracks: HashMap<String, Entry>,
}

pub struct MatchStore {
    path: PathBuf,
    state: Mutex<StoreState>,
    resolving: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    disk_lock: Mutex<()>,
}

#[derive(Default)]
struct StoreState {
    matches: Option<Matches>,
    forgotten: bool,
    generation: u64,
    saved_generation: u64,
    saver_running: bool,
}

fn stores() -> std::sync::MutexGuard<'static, HashMap<PathBuf, Arc<MatchStore>>> {
    static STORES: OnceLock<Mutex<HashMap<PathBuf, Arc<MatchStore>>>> = OnceLock::new();
    STORES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

impl MatchStore {
    fn open(path: &Path) -> Arc<Self> {
        stores()
            .entry(path.to_path_buf())
            .or_insert_with(|| {
                Arc::new(MatchStore {
                    path: path.to_path_buf(),
                    state: Mutex::new(StoreState::default()),
                    resolving: Mutex::new(HashMap::new()),
                    disk_lock: Mutex::new(()),
                })
            })
            .clone()
    }

    fn track_lock(&self, track_id: &str) -> Arc<Mutex<()>> {
        let mut locks = self.resolving.lock().unwrap_or_else(|e| e.into_inner());
        if locks.len() > 256 {
            locks.retain(|_, lock| Arc::strong_count(lock) > 1);
        }
        locks
            .entry(track_id.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    fn with<T: Default>(&self, work: impl FnOnce(&mut Matches) -> T) -> T {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.forgotten {
            return T::default();
        }
        let matches = state.matches.get_or_insert_with(|| self.load());
        work(matches)
    }

    fn load(&self) -> Matches {
        std::fs::read(&self.path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Matches>(&bytes).ok())
            .filter(|matches| matches.version == MATCHES_VERSION)
            .unwrap_or(Matches {
                version: MATCHES_VERSION,
                tracks: HashMap::new(),
            })
    }

    fn write_bytes(&self, bytes: &[u8]) {
        let _disk = self.disk_lock.lock().unwrap_or_else(|e| e.into_inner());
        if self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .forgotten
        {
            return;
        }
        if let Err(e) = write_atomic(&self.path, bytes) {
            log::warn!("spotify: cannot save track matches: {e}");
        }
    }

    fn save_now(&self) {
        let snapshot = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.forgotten {
                return;
            }
            let Some(matches) = state.matches.as_ref() else {
                return;
            };
            let generation = state.generation;
            let bytes = match serde_json::to_vec(matches) {
                Ok(bytes) => bytes,
                Err(e) => {
                    log::warn!("spotify: cannot serialize track matches: {e}");
                    return;
                }
            };
            state.saved_generation = generation;
            bytes
        };
        self.write_bytes(&snapshot);
    }

    fn schedule_save(self: &Arc<Self>) {
        let should_spawn = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.forgotten || state.saver_running {
                false
            } else {
                state.saver_running = true;
                true
            }
        };
        if !should_spawn {
            return;
        }
        let store = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("spotify-matches-save".into())
            .spawn(move || {
                loop {
                    let next = {
                        let mut state = store.state.lock().unwrap_or_else(|e| e.into_inner());
                        if state.forgotten || state.saved_generation >= state.generation {
                            state.saver_running = false;
                            None
                        } else if let Some(matches) = state.matches.as_ref() {
                            let generation = state.generation;
                            let bytes = serde_json::to_vec(matches).ok();
                            state.saved_generation = generation;
                            bytes
                        } else {
                            state.saver_running = false;
                            None
                        }
                    };
                    let Some(bytes) = next else {
                        break;
                    };
                    store.write_bytes(&bytes);
                }
            });
        if spawned.is_err() {
            self.state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .saver_running = false;
            self.save_now();
        }
    }

    fn video(&self, track_id: &str) -> Option<String> {
        self.with(|matches| matches.tracks.get(track_id)?.video.clone())
    }

    fn wanted(&self, track_id: &str) -> Option<Wanted> {
        self.with(|matches| Some(matches.tracks.get(track_id)?.wanted.clone()))
    }

    fn set_video(self: &Arc<Self>, track_id: &str, video: &str) {
        let changed = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.forgotten {
                false
            } else {
                let matches = state.matches.get_or_insert_with(|| self.load());
                if let Some(entry) = matches.tracks.get_mut(track_id) {
                    entry.video = Some(video.to_string());
                    state.generation += 1;
                    true
                } else {
                    false
                }
            }
        };
        if changed {
            self.schedule_save();
        }
    }

    fn clear_video(self: &Arc<Self>, track_id: &str, video: &str) {
        let changed = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.forgotten {
                false
            } else {
                let matches = state.matches.get_or_insert_with(|| self.load());
                if let Some(entry) = matches.tracks.get_mut(track_id)
                    && entry.video.as_deref() == Some(video)
                {
                    entry.video = None;
                    state.generation += 1;
                    true
                } else {
                    false
                }
            }
        };
        if changed {
            self.schedule_save();
        }
    }

    fn remember(&self, tracks: impl Iterator<Item = (String, Wanted)>) {
        let changed = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.forgotten {
                false
            } else {
                let matches = state.matches.get_or_insert_with(|| self.load());
                let mut changed = false;
                for (id, wanted) in tracks {
                    match matches.tracks.get_mut(&id) {
                        Some(entry) if entry.wanted == wanted => {}
                        Some(entry) if entry.wanted.same_recording(&wanted) => {
                            entry.wanted = wanted;
                            changed = true;
                        }
                        _ => {
                            matches.tracks.insert(
                                id,
                                Entry {
                                    wanted,
                                    video: None,
                                },
                            );
                            changed = true;
                        }
                    }
                }
                if changed {
                    state.generation += 1;
                }
                changed
            }
        };
        if changed {
            self.save_now();
        }
    }

    fn forget(&self) {
        stores().remove(&self.path);
        let _disk = self.disk_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.forgotten = true;
        state.matches = None;
        let _ = std::fs::remove_file(&self.path);
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!(
        "json.{}-{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&tmp, bytes)?;
    if let Err(error) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str) -> spotify::Track {
        spotify::Track {
            id: id.into(),
            name: "One More Time".into(),
            artists: vec!["Daft Punk".into()],
            album: Some("Discovery".into()),
            album_artists: vec!["Daft Punk".into()],
            image_url: Some("https://i.scdn.co/image/abc".into()),
            duration_ms: Some(320_357),
            track_number: Some(1),
            disc_number: Some(1),
            year: Some(2001),
            ..Default::default()
        }
    }

    #[test]
    fn a_spotify_track_becomes_a_streamable_song() {
        let song = song(track("0DiWol3AO6WpXZgp0goxAV"));
        assert_eq!(song.key, "0DiWol3AO6WpXZgp0goxAV");
        assert_eq!(song.album_artist.as_deref(), Some("Daft Punk"));
        assert_eq!(song.year, Some(2001));
        assert_eq!(song.suffix.as_deref(), Some("m4a"));
        assert_eq!(
            song.cover_key.as_deref(),
            Some("https://i.scdn.co/image/abc")
        );
    }

    #[test]
    fn matches_survive_a_sync_unless_the_track_changed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("matches.json");
        let store = MatchStore::open(&path);
        let wanted = |title: &str, isrc: Option<&str>| Wanted {
            title: title.into(),
            artists: vec!["A".into()],
            album: None,
            duration_ms: Some(1),
            isrc: isrc.map(str::to_string),
        };
        store.remember(
            [
                ("a".to_string(), wanted("x", None)),
                ("b".to_string(), wanted("y", None)),
            ]
            .into_iter(),
        );
        store.set_video("a", "AAAAAAAAAAA");
        store.set_video("b", "BBBBBBBBBBB");
        store.remember(
            [
                ("a".to_string(), wanted("x", Some("USRC10000001"))),
                ("b".to_string(), wanted("renamed", None)),
                ("c".to_string(), wanted("z", None)),
            ]
            .into_iter(),
        );
        // Adding ISRC alone preserves the existing match; renaming clears it.
        assert_eq!(store.video("a").as_deref(), Some("AAAAAAAAAAA"));
        assert_eq!(
            store.wanted("a").unwrap().isrc.as_deref(),
            Some("USRC10000001")
        );
        assert_eq!(store.video("b"), None);
        assert_eq!(store.wanted("c").unwrap().title, "z");

        let reread = MatchStore {
            path: path.clone(),
            state: Mutex::new(StoreState::default()),
            resolving: Mutex::new(HashMap::new()),
            disk_lock: Mutex::new(()),
        };
        assert_eq!(reread.video("a").as_deref(), Some("AAAAAAAAAAA"));

        store.remember(std::iter::empty());
        assert_eq!(store.video("a").as_deref(), Some("AAAAAAAAAAA"));
        store.clear_video("a", "OTHEROTHER0");
        assert_eq!(store.video("a").as_deref(), Some("AAAAAAAAAAA"));
        store.clear_video("a", "AAAAAAAAAAA");
        assert_eq!(store.video("a"), None);
        assert_eq!(store.wanted("a").unwrap().title, "x");

        store.forget();
        assert!(!path.exists());
        store.remember([("d".to_string(), wanted("w", None))].into_iter());
        assert!(!path.exists());
        assert!(!Arc::ptr_eq(&store, &MatchStore::open(&path)));
    }

    #[test]
    fn account_folders_never_collide() {
        assert_ne!(account_dir("a-b"), account_dir("a_b"));
        assert!(account_dir("alice").ends_with("alice"));
    }

    #[test]
    fn only_own_and_collaborative_playlists_are_read() {
        let playlist = |owner: &str, collaborative: bool| spotify::Playlist {
            id: "p".into(),
            name: "P".into(),
            owner_id: Some(owner.into()),
            collaborative,
        };
        assert!(readable_playlist(&playlist("me", false), "me"));
        assert!(readable_playlist(&playlist("them", true), "me"));
        assert!(!readable_playlist(&playlist("spotify", false), "me"));
    }
}
