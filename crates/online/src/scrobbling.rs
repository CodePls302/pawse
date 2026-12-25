//! What a listen becomes: the play history, and what the scrobble services are sent.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use music_library::LibraryRepository;
use scrobble::rewrite::Sample;
use scrobble::{
    AudioscrobblerClient, CsvLog, ListenBrainzClient, NowPlaying, Play, PlayAccumulator, Profile,
    Rewriter, Scrobble, ScrobbleHandle, ScrobbleTarget, should_scrobble,
};

use crate::accounts::ScrobbleSettings;
use crate::server_scrobble::ServerTarget;
use crate::servers::RemoteServer;

const HISTORY_MIN_SECS: u64 = 15;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapturedMeta {
    pub track_id: Option<i64>,
    pub artist: String,
    pub title: String,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub track_number: Option<u32>,
}

struct Current {
    meta: CapturedMeta,
    duration: Duration,
    timestamp: u64,
    started: bool,
}

pub fn targets(
    settings: &ScrobbleSettings,
    servers: Vec<RemoteServer>,
    repo: &Arc<dyn LibraryRepository>,
) -> Vec<Box<dyn ScrobbleTarget>> {
    let mut targets: Vec<Box<dyn ScrobbleTarget>> = Vec::new();

    if settings.lastfm.enabled
        && let Some(session) = &settings.lastfm.session
        && let Some((key, secret)) = scrobble::creds()
    {
        targets.push(Box::new(
            AudioscrobblerClient::new(Profile::lastfm(key, secret))
                .with_session(session.key.clone())
                .with_loves(settings.lastfm.send_loves),
        ));
    }

    if settings.librefm.enabled
        && let Some(session) = &settings.librefm.session
    {
        targets.push(Box::new(
            AudioscrobblerClient::new(Profile::librefm())
                .with_session(session.key.clone())
                .with_loves(settings.librefm.send_loves),
        ));
    }

    if settings.listenbrainz.enabled && !settings.listenbrainz.token.is_empty() {
        targets.push(Box::new(ListenBrainzClient::new(
            settings.listenbrainz.api_root.clone(),
            settings.listenbrainz.token.clone(),
        )));
    }

    if settings.csv_log.enabled && !settings.csv_log.path.is_empty() {
        targets.push(Box::new(CsvLog::new(
            PathBuf::from(&settings.csv_log.path),
            env!("CARGO_PKG_VERSION").to_string(),
        )));
    }

    targets.extend(server_targets(settings, servers, repo));
    targets
}

fn server_targets(
    settings: &ScrobbleSettings,
    servers: Vec<RemoteServer>,
    repo: &Arc<dyn LibraryRepository>,
) -> Vec<Box<dyn ScrobbleTarget>> {
    let wanted: Vec<(RemoteServer, bool, bool)> = servers
        .into_iter()
        .filter_map(|server| {
            let reporting = settings.server(&server.key());
            let kind = server.kind();
            let plays = reporting.plays && kind.reports_plays();
            let likes = reporting.likes && kind.sends_favorites();
            (plays || likes).then_some((server, plays, likes))
        })
        .collect();
    if wanted.is_empty() {
        return Vec::new();
    }
    let ids = crate::remote_sync::source_ids(&**repo);
    wanted
        .into_iter()
        .filter_map(|(server, plays, likes)| {
            let source_id = *ids.get(&server.key())?;
            let target = ServerTarget::new(
                source_id,
                server.kind(),
                server.config.client(),
                repo.clone(),
                plays,
                likes,
            )?;
            Some(Box::new(target) as Box<dyn ScrobbleTarget>)
        })
        .collect()
}

pub fn rewriter(config: &scrobble::RewriteConfig) -> Rewriter {
    let (rewriter, errors) = Rewriter::compile(config);
    for error in errors {
        log::warn!(
            "scrobble: rewrite rule {} skipped: {}",
            error.index + 1,
            error.message
        );
    }
    rewriter
}

type Spawn = Box<dyn Fn(Box<dyn FnOnce() + Send>) + Send>;

/// Follows one player and turns what it plays into history and scrobbles.
pub struct Listener {
    handle: ScrobbleHandle,
    spawn: Spawn,
    pub active: bool,
    pub first_artist_only: bool,
    current: Option<Current>,
    accumulator: PlayAccumulator,
}

impl Listener {
    /// `spawn` runs the database writes off the caller's thread.
    pub fn new(
        handle: ScrobbleHandle,
        active: bool,
        first_artist_only: bool,
        spawn: impl Fn(Box<dyn FnOnce() + Send>) + Send + 'static,
    ) -> Self {
        Self {
            handle,
            spawn: Box::new(spawn),
            active,
            first_artist_only,
            current: None,
            accumulator: PlayAccumulator::new(),
        }
    }

    pub fn handle(&self) -> &ScrobbleHandle {
        &self.handle
    }

    pub fn loaded(&mut self, meta: Option<CapturedMeta>, duration: Duration, playing: bool) {
        let now = Instant::now();
        self.ended_at(now);
        if let Some(meta) = meta.filter(|m| !m.artist.is_empty() && !m.title.is_empty()) {
            self.current = Some(Current {
                meta,
                duration,
                timestamp: 0,
                started: false,
            });
            if playing {
                self.accumulator.on_play(now);
                self.ensure_now_playing();
            }
        }
    }

    pub fn playing(&mut self) {
        self.accumulator.on_play(Instant::now());
        self.ensure_now_playing();
    }

    pub fn paused(&mut self) {
        let now = Instant::now();
        self.accumulator.on_pause(now);
        let duration = self.current.as_ref().map_or(Duration::ZERO, |c| c.duration);
        if self.active && should_scrobble(self.accumulator.played(now), duration) {
            self.commit(now, Commit::Live);
        }
    }

    pub fn ended(&mut self) {
        self.ended_at(Instant::now());
    }

    fn ended_at(&mut self, now: Instant) {
        self.accumulator.on_pause(now);
        self.commit(now, Commit::Final);
        self.current = None;
        self.accumulator.reset();
    }

    /// The write that is left when the app closes, for the caller to run and wait for.
    pub fn last_write(&mut self) -> Option<impl FnOnce() + Send + 'static> {
        let now = Instant::now();
        self.accumulator.on_pause(now);
        let play = self.pending(now, Commit::Final)?;
        let handle = self.handle.clone();
        Some(move || {
            handle.persist(play);
        })
    }

    fn pending(&self, now: Instant, commit: Commit) -> Option<Play> {
        let played = self.accumulator.played(now);
        pending_play(self.current.as_ref()?, played, self.active, commit)
    }

    fn commit(&self, now: Instant, commit: Commit) {
        let Some(play) = self.pending(now, commit) else {
            return;
        };
        let handle = self.handle.clone();
        (self.spawn)(Box::new(move || deliver(&handle, play)));
    }

    fn ensure_now_playing(&mut self) {
        let Some(current) = self.current.as_mut().filter(|current| !current.started) else {
            return;
        };
        current.started = true;
        current.timestamp = unix_now();
        self.handle
            .now_playing(now_playing_of(current), current.meta.track_id);
    }
}

#[derive(Clone, Copy)]
enum Commit {
    Live,
    Final,
}

fn pending_play(current: &Current, played: Duration, active: bool, commit: Commit) -> Option<Play> {
    if !current.started || current.meta.artist.is_empty() || current.meta.title.is_empty() {
        return None;
    }
    let qualified = active && should_scrobble(played, current.duration);
    if !qualified && (matches!(commit, Commit::Live) || played.as_secs() < HISTORY_MIN_SECS) {
        return None;
    }
    Some(Play {
        track_id: current.meta.track_id,
        scrobble: Scrobble {
            artist: current.meta.artist.clone(),
            title: current.meta.title.clone(),
            album: current.meta.album.clone(),
            album_artist: current.meta.album_artist.clone(),
            track_number: current.meta.track_number,
            duration_secs: Some(current.duration.as_secs()),
            timestamp: current.timestamp,
        },
        played_secs: played.as_secs(),
        qualified,
    })
}

fn now_playing_of(current: &Current) -> NowPlaying {
    NowPlaying {
        artist: current.meta.artist.clone(),
        title: current.meta.title.clone(),
        album: current.meta.album.clone(),
        album_artist: current.meta.album_artist.clone(),
        track_number: current.meta.track_number,
        duration_secs: Some(current.duration.as_secs()),
    }
}

fn deliver(handle: &ScrobbleHandle, play: Play) {
    if play.qualified {
        handle.scrobble(play);
    } else {
        handle.persist(play);
    }
}

pub fn captured_meta(
    repo: &dyn LibraryRepository,
    track: &music_library::Track,
    first_artist_only: bool,
) -> CapturedMeta {
    let artist = scrobble::primary_artist(
        &repo.track_artists(track.id).unwrap_or_default(),
        first_artist_only,
    )
    .unwrap_or_default();
    let album = track
        .album_id
        .and_then(|id| repo.album_title(id).ok().flatten());
    let album_artist = track
        .album_id
        .and_then(|id| scrobble::primary_artist(&repo.album_artists(id).unwrap_or_default(), true));
    CapturedMeta {
        track_id: Some(track.id),
        artist,
        title: track.title.clone(),
        album,
        album_artist,
        track_number: track.track_number.and_then(|n| u32::try_from(n).ok()),
    }
}

pub fn love_meta(
    repo: &dyn LibraryRepository,
    track_id: i64,
    first_artist_only: bool,
) -> Option<(String, String)> {
    let track = repo.track(track_id).ok().flatten()?;
    let artist = scrobble::primary_artist(
        &repo.track_artists(track.id).unwrap_or_default(),
        first_artist_only,
    )?;
    Some((artist, track.title))
}

/// Every track as a scrobble service would see it, for a preview of the rewrite rules.
pub fn library_samples(repo: &dyn LibraryRepository, first_only: bool) -> Vec<Sample> {
    let tracks = repo.all_tracks().unwrap_or_else(|e| {
        log::warn!("scrobble rules: could not read tracks for the preview: {e}");
        Vec::new()
    });
    let albums: std::collections::HashMap<i64, (String, String)> = repo
        .albums()
        .unwrap_or_else(|e| {
            log::warn!("scrobble rules: could not read albums for the preview: {e}");
            Vec::new()
        })
        .into_iter()
        .map(|a| (a.id, (a.title, a.artist_name)))
        .collect();
    let ids: Vec<i64> = tracks.iter().map(|t| t.id).collect();
    let artists = repo.track_artists_map(&ids).unwrap_or_else(|e| {
        log::warn!("scrobble rules: could not read artists for the preview: {e}");
        Default::default()
    });
    tracks
        .into_iter()
        .map(|track| {
            let album = track.album_id.and_then(|id| albums.get(&id));
            Sample {
                artist: artists
                    .get(&track.id)
                    .and_then(|names| scrobble::primary_artist(names, first_only))
                    .unwrap_or_default(),
                title: track.title,
                album: album.map(|(title, _)| title.clone()),
                album_artist: album
                    .map(|(_, artist)| artist.clone())
                    .filter(|a| !a.is_empty()),
            }
        })
        .collect()
}

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_current(duration_secs: u64) -> Current {
        Current {
            meta: CapturedMeta {
                track_id: Some(7),
                artist: "Tool".into(),
                title: "Pneuma".into(),
                album: None,
                album_artist: None,
                track_number: None,
            },
            duration: Duration::from_secs(duration_secs),
            timestamp: 1_700_000_000,
            started: true,
        }
    }

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn pausing_before_the_scrobble_threshold_commits_nothing() {
        let current = a_current(300);
        assert!(
            pending_play(&current, secs(30), true, Commit::Live).is_none(),
            "a 30s pause in a 300s track must not consume the play"
        );
    }

    #[test]
    fn the_same_track_finished_later_still_qualifies() {
        let current = a_current(300);
        let play = pending_play(&current, secs(300), true, Commit::Final).unwrap();
        assert!(play.qualified);
        assert_eq!(play.played_secs, 300);
    }

    #[test]
    fn a_qualified_pause_commits_early_and_the_end_commits_the_real_total() {
        let current = a_current(300);
        let early = pending_play(&current, secs(200), true, Commit::Live).unwrap();
        assert!(early.qualified);
        assert_eq!(early.played_secs, 200);

        let total = pending_play(&current, secs(300), true, Commit::Final).unwrap();
        assert_eq!(total.played_secs, 300);
        assert_eq!(
            total.scrobble.timestamp, early.scrobble.timestamp,
            "both commits must land on the same row, so the store merges them"
        );
    }

    #[test]
    fn a_click_through_is_never_recorded() {
        let current = a_current(300);
        assert!(pending_play(&current, secs(14), true, Commit::Final).is_none());
        assert!(pending_play(&current, secs(15), true, Commit::Final).is_some());
    }

    #[test]
    fn a_skip_past_the_floor_is_history_without_delivery() {
        let current = a_current(600);
        let play = pending_play(&current, secs(25), true, Commit::Final).unwrap();
        assert!(!play.qualified);
        assert_eq!(play.played_secs, 25);
    }

    #[test]
    fn history_is_recorded_with_scrobbling_switched_off() {
        let current = a_current(300);
        let play = pending_play(&current, secs(300), false, Commit::Final).unwrap();
        assert!(!play.qualified, "nothing may be queued for delivery");
        assert_eq!(play.played_secs, 300, "but the listen is still history");
    }

    #[test]
    fn a_track_that_never_started_is_ignored() {
        let mut current = a_current(300);
        current.started = false;
        assert!(pending_play(&current, secs(300), true, Commit::Final).is_none());
    }

    #[test]
    fn a_track_under_thirty_seconds_never_qualifies() {
        let current = a_current(29);
        let play = pending_play(&current, secs(29), true, Commit::Final).unwrap();
        assert!(!play.qualified);
    }
}

#[cfg(test)]
mod flow_tests;
