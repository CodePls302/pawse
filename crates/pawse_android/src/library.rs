//! The catalogue: filling it from what Android lets the app see, and listing it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use app_core::fuzzy::fuzzy_sorted;
use app_core::settings::LibraryLayout;
use app_core::view_order::{self, AlbumKey, ArtistKey, SectionKey};
use app_core::{playlist_files, playlist_summary};
use audio_common::AudioSource as _;
use audio_common::ReplayGain;
use i18n::strings;
use music_indexer::ingest::{settle_derived_rows, to_scan_track};
use music_indexer::{
    AUDIO_EXTENSIONS, CUE_EXTENSIONS, ScanEvent, ScannedTrack, SourceSet, StampedFile,
};
use music_library::{
    AlbumSummary, AllTracksSort, LibraryRepository, LocalFolder, NO_METADATA_ALBUM_ID,
    NO_METADATA_ARTIST_ID, PlaylistSummary, Result, SqliteLibrary, StoredLoudness, Track,
};
use nucleo_matcher::{Config, Matcher};
use online::remote_media::RemoteMedia;

use crate::network::{Connection, aside};
use crate::player::{Source, Tracks};
use crate::prefs::{Preferences, Store};
use crate::relay::RemoteTrack;
use crate::rows::{self, Kind, Row, duration};
use crate::similar::{heard_genres, heard_in_albums};
use crate::stream::TrackFile;

const SEARCH_LIMIT: usize = 200;
/// How many covers make a mosaic.
const MOSAIC: usize = 4;
const LOUDNESS_VERSION: u32 = 1;
/// A guess from a few places in the file is made while the listener waits.
const LOUDNESS_BUDGET: Duration = Duration::from_millis(120);
/// Reading a few places in these means decoding most of the file.
const SLOW_TO_SAMPLE: [&str; 3] = ["ape", "dsf", "dff"];

/// A file as Android's media index reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaFile {
    pub path: String,
    pub modified: u64,
    pub size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scanned {
    Unchanged,
    Changed,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum View {
    Tracks,
    Albums,
    Artists,
    Genres,
    /// With what the listener filters them by.
    Playlists(String),
    /// All of them, without their groups.
    EveryPlaylist,
    /// The playlists a track can be added to.
    OwnPlaylists,
    Album(i64),
    Artist(i64),
    Genre(String),
    Playlist(i64),
    Liked,
    Search(String),
    /// Albums whose files have no picture anywhere.
    Coverless,
}

/// What the top of a page says about what it lists.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub title: String,
    pub subtitle: String,
    pub detail: String,
    pub covers: Vec<i64>,
    pub flags: String,
    pub tracks: usize,
}

/// Every track once, ready to be searched, shown or played. Built on first use and kept
/// through a scan, which empties the tables it refills: playback must not notice.
#[derive(Default)]
struct Catalog {
    tracks: Vec<Listed>,
    by_id: HashMap<i64, usize>,
}

#[derive(Debug, Clone)]
pub struct Listed {
    pub track: Track,
    pub artists: String,
    pub album: String,
}

/// What a track row shows besides its title.
#[derive(Clone, Copy)]
struct Look {
    numbered: bool,
    artist: bool,
    album: bool,
    year: bool,
    length: bool,
}

impl Look {
    fn of(settings: &Preferences) -> Self {
        Self {
            numbered: false,
            artist: settings.playlists_show_artist,
            album: settings.playlists_show_album,
            year: settings.playlists_show_year,
            length: settings.show_track_duration,
        }
    }

    fn numbered(settings: &Preferences) -> Self {
        Self {
            numbered: true,
            artist: true,
            album: false,
            year: false,
            length: settings.show_track_duration,
        }
    }

    fn row(self, listed: &Listed, discs: bool) -> Row {
        let track = &listed.track;
        let mut row = Row::new(Kind::Track, track.id, track.title.as_str());
        let year = track.year.filter(|year| self.year && *year > 0);
        row.detail = [
            self.artist.then_some(listed.artists.as_str()),
            self.album.then_some(listed.album.as_str()),
            year.map(|year| year.to_string()).as_deref(),
        ]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        row.covers.extend(track.cover_art_id);
        if self.length {
            row.trail = track.duration_ms.map(duration).unwrap_or_default();
        }
        if self.numbered {
            row.lead = match track.track_number {
                Some(number) if discs => format!("{}·{number}", track.disc_number),
                Some(number) => number.to_string(),
                None => "·".to_string(),
            };
        }
        let marks = [
            (track.available, rows::GONE, false),
            (track.liked, rows::LIKED, true),
            (track.is_cue, rows::CUE, true),
            (track.is_remote(), rows::REMOTE, true),
        ];
        row.flags.extend(
            marks
                .iter()
                .filter(|(is, _, wanted)| is == wanted)
                .map(|(_, flag, _)| flag),
        );
        row
    }
}

/// The filter of a list, in the order it is best shown.
fn matching<K>(query: &str, names: impl IntoIterator<Item = (K, String)>) -> Vec<K> {
    fuzzy_sorted(&mut Matcher::new(Config::DEFAULT), query, names)
}

/// Rows with the heading of every section put before it.
fn sectioned(rows: Vec<Row>, keys: &[SectionKey]) -> Vec<Row> {
    let order: Vec<usize> = (0..rows.len()).collect();
    let mut rows = rows.into_iter();
    let mut out = Vec::new();
    for section in view_order::sections(&order, |at| keys[at]) {
        out.push(Row::header(section.key.label()));
        out.extend(rows.by_ref().take(section.rows.len()));
    }
    out
}

pub struct Library {
    repo: Arc<SqliteLibrary>,
    pub media: RemoteMedia,
    connection: Connection,
    /// Filling the catalogue, from files or from servers, is one at a time.
    filling: Mutex<()>,
    settings: Arc<Store>,
    lists: Mutex<HashMap<i64, Arc<Vec<Row>>>>,
    last_list: AtomicI64,
    catalog: Mutex<Option<Arc<Catalog>>>,
    /// Files another app asked to play. They get negative ids and are not kept.
    guests: Mutex<Vec<Listed>>,
    scanned: AtomicUsize,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn has_extension(path: &Path, known: &[&str]) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| known.iter().any(|k| k.eq_ignore_ascii_case(extension)))
}

fn track_file(track: &Track) -> Option<TrackFile> {
    Some(TrackFile {
        path: track.local_file()?.to_path_buf(),
        start_ms: u64::try_from(track.start_offset_ms).unwrap_or(0),
        duration_ms: track
            .duration_ms
            .filter(|_| track.is_cue)
            .and_then(|ms| u64::try_from(ms).ok()),
    })
}

/// Music the decoder plays, in containers the tag reader does not know.
const UNTAGGED_EXTENSIONS: &[&str] = &["mka", "caf", "mp1", "mp2"];

/// A track that goes by its file's name, provided the decoder can play it.
fn without_tags(path: &Path) -> anyhow::Result<ScannedTrack> {
    if let Ok(track) = music_indexer::metadata::read_metadata(path) {
        return Ok(track);
    }
    let decoder = audio_decoder::Decoder::open(path)?;
    Ok(ScannedTrack {
        path: path.to_path_buf(),
        title: path
            .file_stem()
            .map(|name| name.to_string_lossy().into_owned()),
        artist_names: Vec::new(),
        album_artist_names: Vec::new(),
        album_title: None,
        track_number: None,
        disc_number: None,
        year: None,
        release_id: None,
        release_year: None,
        genres: Vec::new(),
        duration_ms: decoder.duration().map(|length| length.as_millis() as u64),
        cover_art: None,
        start_offset_ms: None,
        bitrate: None,
        is_cue: false,
        lyrics: Vec::new(),
    })
}

impl Library {
    pub fn open(
        database: &Path,
        settings: Arc<Store>,
        media: RemoteMedia,
        connection: Connection,
    ) -> Result<Self> {
        Ok(Self {
            repo: Arc::new(SqliteLibrary::open_at(database)?),
            media,
            connection,
            filling: Mutex::default(),
            settings,
            lists: Mutex::default(),
            last_list: AtomicI64::new(0),
            catalog: Mutex::default(),
            guests: Mutex::default(),
            scanned: AtomicUsize::new(0),
        })
    }

    pub fn repo(&self) -> &SqliteLibrary {
        &self.repo
    }

    pub fn shared_repo(&self) -> Arc<dyn LibraryRepository> {
        self.repo.clone()
    }

    /// Put what the servers said they have into the catalogue.
    pub fn take_in_servers(&self) -> Result<()> {
        let _one_at_a_time = lock(&self.filling);
        self.repo.project_remote()?;
        settle_derived_rows(&*self.repo, "servers");
        self.forget();
        Ok(())
    }

    /// Whether ids are about to change.
    pub fn is_filling(&self) -> bool {
        self.filling.try_lock().is_err()
    }

    /// Tracks read so far by the scan in progress.
    pub fn progress(&self) -> usize {
        self.scanned.load(Ordering::Relaxed)
    }

    /// Bring the catalogue in line with `files`. `roots` are the storage volumes mounted
    /// now; tracks on a volume that is gone are hidden, not forgotten.
    pub fn scan(&self, roots: &[String], files: Vec<MediaFile>) -> Scanned {
        self.scanned.store(0, Ordering::Relaxed);
        let _one_at_a_time = lock(&self.filling);
        match self.scan_files(roots, files) {
            Ok(false) => Scanned::Unchanged,
            Ok(true) => {
                self.forget();
                Scanned::Changed
            }
            Err(error) => {
                log::error!("scan failed: {error}");
                Scanned::Failed
            }
        }
    }

    /// What was read of the library is out of date.
    pub fn forget(&self) {
        *lock(&self.catalog) = None;
    }

    fn scan_files(&self, roots: &[String], mut files: Vec<MediaFile>) -> Result<bool> {
        let chosen = self.settings.with(|s| s.music_folders.clone());
        if !chosen.is_empty() {
            files.retain(|file| {
                chosen
                    .iter()
                    .any(|folder| Path::new(&file.path).starts_with(folder))
            });
        }
        let playlists = self.playlist_files(&files);
        let pick = |known: &[&str]| -> Vec<PathBuf> {
            files
                .iter()
                .filter(|file| has_extension(Path::new(&file.path), known))
                .map(|file| PathBuf::from(&file.path))
                .collect()
        };
        let mut untagged = pick(UNTAGGED_EXTENSIONS);
        let sources = SourceSet {
            cue_files: pick(CUE_EXTENSIONS),
            audio_files: pick(AUDIO_EXTENSIONS),
            playlist_files: Vec::new(),
            fingerprint: music_indexer::fingerprint(
                files
                    .into_iter()
                    .filter(|file| !playlist_file::is_playlist(Path::new(&file.path)))
                    .map(|file| (file.path, u128::from(file.modified), file.size))
                    .collect(),
            ),
        };
        let folders = self.folders(roots)?;
        let folders_key = folders
            .iter()
            .map(|folder| format!("{}{}", if folder.available { "" } else { "?" }, folder.path))
            .collect::<Vec<_>>()
            .join("\n");
        if self.repo.scan_fingerprint()?.as_ref() == Some(&sources.fingerprint)
            && self.repo.scan_folders()?.as_ref() == Some(&folders_key)
        {
            return self.follow_playlist_files(playlists, &folders, false);
        }

        let fingerprint = sources.fingerprint.clone();
        self.repo.reconcile_local_sources(&folders)?;
        let known: HashSet<String> = self
            .repo
            .cover_art_hashes()?
            .into_iter()
            .map(|(hash, _)| hash)
            .collect();
        let mut session = self.repo.open_scan_session()?;
        session.clear()?;

        // Bounded, so cover bytes cannot pile up when parsing outruns the database.
        let (sender, receiver) = flume::bounded(256);
        let parser = std::thread::spawn(move || music_indexer::run(sources, known, sender));
        let mut completed = false;
        for event in receiver {
            match event {
                ScanEvent::Cover {
                    hash,
                    small,
                    large,
                    source_path,
                    embedded,
                } => session.add_cover(&hash, small, large, &source_path, embedded)?,
                ScanEvent::Track(track) => session.add_track(to_scan_track(track))?,
                ScanEvent::Progress { scanned } => self.scanned.store(scanned, Ordering::Relaxed),
                ScanEvent::Error { path, error } => {
                    log::warn!("no tags in {}: {error}", path.display());
                    untagged.push(path);
                }
                ScanEvent::Complete => completed = true,
            }
        }
        for path in untagged {
            match without_tags(&path) {
                Ok(track) => session.add_track(to_scan_track(track.into_prepared(None)))?,
                Err(error) => log::warn!("cannot play {}: {error}", path.display()),
            }
        }
        if parser.join().is_err() || !completed {
            return Err(music_library::LibraryError::InvalidData(
                "indexing stopped early".into(),
            ));
        }
        session.finish()?;
        settle_derived_rows(&*self.repo, "scan");
        self.repo.set_scan_meta(&fingerprint, &folders_key)?;
        self.follow_playlist_files(playlists, &folders, true)?;
        self.repo.maintain_storage()?;
        Ok(true)
    }

    /// The playlist files to follow, `None` for not doing that.
    fn playlist_files(&self, files: &[MediaFile]) -> Option<Vec<StampedFile>> {
        self.settings.with(|s| s.folder_playlists).then(|| {
            files
                .iter()
                .filter(|file| playlist_file::is_playlist(Path::new(&file.path)))
                .map(|file| StampedFile {
                    path: PathBuf::from(&file.path),
                    mtime: file.modified as i64,
                    size: file.size as i64,
                })
                .collect()
        })
    }

    fn follow_playlist_files(
        &self,
        files: Option<Vec<StampedFile>>,
        folders: &[LocalFolder],
        full: bool,
    ) -> Result<bool> {
        let Some(files) = files else {
            return self.repo.clear_file_playlists();
        };
        let offline: Vec<PathBuf> = folders
            .iter()
            .filter(|folder| !folder.available)
            .map(|folder| PathBuf::from(&folder.path))
            .collect();
        let before = self.repo.file_playlist_stamps()?;
        playlist_files::sync_folder(&*self.repo, &files, &offline, full)?;
        Ok(before != self.repo.file_playlist_stamps()?)
    }

    fn folders(&self, roots: &[String]) -> Result<Vec<LocalFolder>> {
        let gone = self
            .repo
            .sources()?
            .into_iter()
            .filter(|source| source.kind == "local" && source.enabled)
            .map(|source| source.uri)
            .filter(|uri| !roots.contains(uri));
        let mut folders: Vec<LocalFolder> = roots
            .iter()
            .map(|root| (root.clone(), true))
            .chain(gone.map(|uri| (uri, false)))
            .map(|(path, available)| LocalFolder { path, available })
            .collect();
        folders.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(folders)
    }

    /// Build a list and return a handle for [`list`](Self::list). Handles are looked up,
    /// not dereferenced, so a stale one is an empty list and never a dangling pointer.
    pub fn open_list(&self, rows: Vec<Row>) -> i64 {
        let handle = self.last_list.fetch_add(1, Ordering::Relaxed) + 1;
        lock(&self.lists).insert(handle, Arc::new(rows));
        handle
    }

    pub fn list(&self, handle: i64) -> Arc<Vec<Row>> {
        lock(&self.lists).get(&handle).cloned().unwrap_or_default()
    }

    pub fn close_list(&self, handle: i64) {
        lock(&self.lists).remove(&handle);
    }

    pub fn rows(&self, view: &View) -> Result<Vec<Row>> {
        let settings = self.settings.get();
        match view {
            View::Tracks => {
                let mut tracks = self
                    .repo
                    .all_tracks_sorted(settings.all_tracks_sort, settings.all_tracks_sort_desc)?;
                tracks.retain(|track| track.available);
                let mut look = Look::of(&settings);
                look.album |= settings.all_tracks_sort == AllTracksSort::Album;
                look.year |= settings.all_tracks_sort == AllTracksSort::Year;
                self.track_rows(tracks, look)
            }
            View::Albums => self.albums(&settings),
            View::Artists => self.artists(&settings),
            View::Genres => {
                let heard = heard_genres(&settings);
                let covers = self.repo.genre_album_covers(heard.as_ref())?;
                Ok(self
                    .repo
                    .genres(heard.as_ref())?
                    .into_iter()
                    .map(|genre| {
                        let mut row = Row::new(Kind::Genre, 0, genre.name);
                        row.detail = strings().n_tracks(genre.track_count);
                        row.covers = mosaic(covers.get(&genre.key));
                        row.key = genre.key;
                        row
                    })
                    .collect())
            }
            View::Playlists(filter) if filter.trim().is_empty() => self.playlists(&settings),
            View::Playlists(filter) => {
                let all = self.rows(&View::EveryPlaylist)?;
                Ok(pick(filter.trim(), all, |row| row.title.clone()))
            }
            View::EveryPlaylist => {
                let covers = self.repo.playlist_cover_ids()?;
                let all = self.repo.playlists()?;
                Ok(all.iter().map(|p| playlist_row(p, &covers)).collect())
            }
            View::OwnPlaylists => {
                let covers = self.repo.playlist_cover_ids()?;
                Ok(self
                    .repo
                    .playlists()?
                    .iter()
                    .filter(|playlist| playlist.file_path.is_none())
                    .map(|playlist| playlist_row(playlist, &covers))
                    .collect())
            }
            View::Album(id) => {
                let tracks = self.repo.tracks_for_album(*id)?;
                self.album_tracks(tracks, &settings)
            }
            View::Artist(id) => {
                let mut rows = Vec::new();
                for album in self.repo.albums()? {
                    if album.artist_id == Some(*id) {
                        let mut row = album_row(&album);
                        row.detail = year_of(&album);
                        row.trail = String::new();
                        rows.push(row);
                    }
                }
                let tracks = self.repo.tracks_by_artist(*id, settings.artists_grouping)?;
                if !rows.is_empty() {
                    rows.insert(0, Row::header(strings().tab_albums.clone()));
                    rows.push(Row::header(strings().all_tracks.clone()));
                }
                let mut look = Look::of(&settings);
                look.artist =
                    settings.artists_grouping == music_library::ArtistGrouping::TrackArtist;
                look.album = true;
                rows.extend(self.track_rows(shown(tracks, false), look)?);
                Ok(rows)
            }
            View::Genre(key) => {
                let tracks = self.repo.tracks_by_genre(
                    key,
                    settings.genres_sort,
                    settings.genres_sort_desc,
                    heard_genres(&settings).as_ref(),
                )?;
                self.track_rows(shown(tracks, false), Look::of(&settings))
            }
            View::Playlist(id) => self.ordered_rows(self.repo.tracks_for_playlist(*id)?, &settings),
            View::Liked => self.ordered_rows(self.repo.liked_tracks()?, &settings),
            View::Search(query) => self.search(query, &settings),
            View::Coverless => Ok(self
                .repo
                .albums()?
                .iter()
                .filter(|album| album.cover_art_id.is_none() && album.id != NO_METADATA_ALBUM_ID)
                .map(album_row)
                .collect()),
        }
    }

    /// The genres in the tags of albums, and behind them those that were heard.
    fn all_genres(
        &self,
        mut tagged: HashMap<i64, Vec<String>>,
        album: Option<i64>,
        settings: &Preferences,
    ) -> HashMap<i64, Vec<String>> {
        if heard_genres(settings).is_some() {
            for (id, heard) in heard_in_albums(self.repo(), &tagged, album) {
                tagged.entry(id).or_default().extend(heard);
            }
        }
        tagged
    }

    fn listed(&self, tracks: Vec<Track>, album: bool) -> Result<Vec<Listed>> {
        let ids: Vec<i64> = tracks.iter().map(|track| track.id).collect();
        let mut artists = self.repo.track_artists_map(&ids)?;
        let mut albums = if album {
            self.repo.track_albums_map(&ids)?
        } else {
            HashMap::new()
        };
        Ok(tracks
            .into_iter()
            .map(|track| Listed {
                artists: artists.remove(&track.id).unwrap_or_default().join(", "),
                album: albums.remove(&track.id).unwrap_or_default(),
                track,
            })
            .collect())
    }

    fn track_rows(&self, tracks: Vec<Track>, look: Look) -> Result<Vec<Row>> {
        let tracks = self.listed(tracks, look.album)?;
        Ok(tracks.iter().map(|track| look.row(track, false)).collect())
    }

    /// Rows the listener can move: each knows its place, also when others are hidden.
    fn ordered_rows(&self, tracks: Vec<Track>, settings: &Preferences) -> Result<Vec<Row>> {
        let keep = |track: &Track| track.available || settings.playlists_show_unavailable;
        let places: Vec<usize> = (0..tracks.len()).filter(|&at| keep(&tracks[at])).collect();
        let tracks = shown(tracks, settings.playlists_show_unavailable);
        let mut rows = self.track_rows(tracks, Look::of(settings))?;
        for (row, place) in rows.iter_mut().zip(places) {
            row.key = place.to_string();
        }
        Ok(rows)
    }

    fn album_tracks(&self, tracks: Vec<Track>, settings: &Preferences) -> Result<Vec<Row>> {
        let tracks = self.listed(shown(tracks, false), false)?;
        let discs = tracks.iter().any(|t| t.track.disc_number > 1);
        let look = Look::numbered(settings);
        let mut rows = Vec::new();
        let mut disc = None;
        for listed in &tracks {
            let number = listed.track.disc_number;
            if discs && disc.replace(number) != Some(number) {
                rows.push(Row::header(strings().disc(number.max(1) as u32)));
            }
            rows.push(look.row(listed, false));
        }
        Ok(rows)
    }

    fn albums(&self, settings: &Preferences) -> Result<Vec<Row>> {
        let albums = self.repo.albums()?;
        let keys: Vec<AlbumKey> = albums.iter().map(AlbumKey::of).collect();
        let sort = settings.albums_sort;
        let order = view_order::order_albums(&keys, sort, settings.albums_sort_desc);
        let genres = if settings.albums_show_genre && settings.albums_layout == LibraryLayout::List
        {
            self.all_genres(self.repo.album_genres_map()?, None, settings)
        } else {
            HashMap::new()
        };
        let rows = order
            .iter()
            .map(|&at| {
                let album = &albums[at];
                let mut row = album_row(album);
                if !settings.albums_show_artist {
                    row.detail = String::new();
                }
                if !settings.albums_show_year {
                    row.trail = String::new();
                }
                if let Some(genres) = genres.get(&album.id) {
                    row.lead = genres.join(", ");
                }
                row
            })
            .collect();
        if !settings.albums_grouped {
            return Ok(rows);
        }
        let sections: Vec<_> = order.iter().map(|&at| keys[at].section(sort)).collect();
        Ok(sectioned(rows, &sections))
    }

    fn artists(&self, settings: &Preferences) -> Result<Vec<Row>> {
        let grouping = settings.artists_grouping;
        let artists = self.repo.artists(grouping)?;
        let covers = self.repo.artist_album_covers(grouping)?;
        let photos = if settings.artist_info_from_internet {
            self.repo.artists_with_photo()?
        } else {
            HashSet::new()
        };
        let keys: Vec<ArtistKey> = artists.iter().map(ArtistKey::of).collect();
        let sort = settings.artists_sort;
        let order = view_order::order_artists(&keys, sort, settings.artists_sort_desc);
        let rows = order
            .iter()
            .map(|&at| {
                let artist = &artists[at];
                let name = if artist.id == NO_METADATA_ARTIST_ID {
                    strings().no_metadata.to_string()
                } else {
                    artist.name.clone()
                };
                let mut row = Row::new(Kind::Artist, artist.id, name);
                row.detail = strings().n_tracks(artist.track_count);
                row.covers = if photos.contains(&artist.id) {
                    vec![-artist.id]
                } else {
                    mosaic(covers.get(&artist.id))
                };
                row
            })
            .collect();
        if !settings.artists_grouped || sort != app_core::settings::ArtistsSort::Name {
            return Ok(rows);
        }
        let sections: Vec<_> = order.iter().map(|&at| keys[at].section()).collect();
        Ok(sectioned(rows, &sections))
    }

    /// Pinned ones, then the groups with what they hold, then the rest.
    fn playlists(&self, settings: &Preferences) -> Result<Vec<Row>> {
        let covers = self.repo.playlist_cover_ids()?;
        let playlists = self.repo.playlists()?;
        let groups = self.repo.playlist_groups()?;
        let known: HashSet<i64> = groups.iter().map(|group| group.id).collect();
        let row = |playlist| playlist_row(playlist, &covers);
        let mut rows: Vec<Row> = playlists.iter().filter(|p| p.pinned).map(row).collect();
        for group in groups {
            let members: Vec<&PlaylistSummary> = playlists
                .iter()
                .filter(|p| !p.pinned && p.group_id == Some(group.id))
                .collect();
            let mut fold = Row::new(Kind::Group, group.id, group.name);
            fold.trail = members.len().to_string();
            if settings.collapsed_playlist_groups.contains(&group.id) {
                fold.flags.push(rows::FOLDED);
                rows.push(fold);
            } else {
                rows.push(fold);
                rows.extend(members.into_iter().map(row));
            }
        }
        rows.extend(
            playlists
                .iter()
                .filter(|p| !p.pinned && !p.group_id.is_some_and(|group| known.contains(&group)))
                .map(row),
        );
        Ok(rows)
    }

    fn catalog(&self) -> Result<Arc<Catalog>> {
        if let Some(catalog) = lock(&self.catalog).as_ref() {
            return Ok(Arc::clone(catalog));
        }
        let mut tracks = self.repo.all_tracks()?;
        tracks.retain(|track| track.available);
        let tracks = self.listed(tracks, true)?;
        let catalog = Arc::new(Catalog {
            by_id: tracks
                .iter()
                .enumerate()
                .map(|(at, listed)| (listed.track.id, at))
                .collect(),
            tracks,
        });
        *lock(&self.catalog) = Some(Arc::clone(&catalog));
        Ok(catalog)
    }

    /// A track of the library, or one another app sent.
    pub fn find(&self, id: i64) -> Option<Listed> {
        if id < 0 {
            return lock(&self.guests)
                .iter()
                .find(|g| g.track.id == id)
                .cloned();
        }
        let catalog = self.catalog().ok()?;
        catalog.tracks.get(*catalog.by_id.get(&id)?).cloned()
    }

    fn search(&self, query: &str, settings: &Preferences) -> Result<Vec<Row>> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let grouping = settings.artists_grouping;
        let names = self.repo.artist_search_haystacks(grouping)?;
        let artists = pick(query, self.artists(settings)?, |row| {
            names.get(&row.id).unwrap_or(&row.title).clone()
        });
        let haystacks: HashMap<i64, String> = self
            .repo
            .album_search_entries()?
            .into_iter()
            .map(|entry| (entry.album_id, entry.haystack))
            .collect();
        let albums = self.repo.albums()?.iter().map(album_row).collect();
        let albums = pick(query, albums, |row| {
            haystacks.get(&row.id).unwrap_or(&row.title).clone()
        });
        let genres = if settings.genres_enabled {
            pick(query, self.rows(&View::Genres)?, |row| row.title.clone())
        } else {
            Vec::new()
        };
        let playlists = if settings.playlists_enabled {
            pick(query, self.rows(&View::EveryPlaylist)?, |row| {
                row.title.clone()
            })
        } else {
            Vec::new()
        };
        let catalog = self.catalog()?;
        let look = Look {
            album: true,
            ..Look::of(settings)
        };
        let tracks = matching(
            query,
            catalog.tracks.iter().map(|listed| {
                let title = &listed.track.title;
                (
                    listed,
                    format!("{title} {} {}", listed.artists, listed.album),
                )
            }),
        )
        .into_iter()
        .take(SEARCH_LIMIT)
        .map(|listed| look.row(listed, false))
        .collect();
        let mut found = Vec::new();
        for (title, rows) in [
            (&strings().tab_artists, artists),
            (&strings().tab_albums, albums),
            (&strings().tab_playlists, playlists),
            (&strings().tab_genres, genres),
            (&strings().all_tracks, tracks),
        ] {
            if !rows.is_empty() {
                found.push(Row::header(title.clone()));
                found.extend(rows);
            }
        }
        Ok(found)
    }

    /// One row per id, in order; tracks the library lost keep their slot.
    pub fn rows_for(&self, ids: &[i64]) -> Result<Vec<Row>> {
        let look = Look {
            artist: true,
            album: false,
            year: false,
            ..self.settings.with(Look::of)
        };
        Ok(ids
            .iter()
            .map(|id| match self.find(*id) {
                Some(listed) => look.row(&listed, false),
                None => {
                    let mut row = Row::new(Kind::Track, *id, strings().unknown.clone());
                    row.flags.push(rows::GONE);
                    row
                }
            })
            .collect())
    }

    pub fn known_tracks(&self) -> Result<HashSet<i64>> {
        let mut known: HashSet<i64> = self.catalog()?.by_id.keys().copied().collect();
        known.extend(lock(&self.guests).iter().map(|guest| guest.track.id));
        Ok(known)
    }

    /// Take in files another app handed over. Those the library has are played from there.
    pub fn welcome(&self, files: &[PathBuf]) -> Result<Vec<i64>> {
        let paths: Vec<String> = files
            .iter()
            .map(|file| file.to_string_lossy().into_owned())
            .collect();
        let known = self.repo.local_items_by_path(&paths)?;
        let mut ids = Vec::new();
        for (file, path) in files.iter().zip(&paths) {
            if let Some(items) = known.get(path).filter(|items| !items.is_empty()) {
                ids.extend(items);
                continue;
            }
            let name = file.file_stem().unwrap_or_default().to_string_lossy();
            let tags = music_indexer::metadata::read_metadata(file)
                .or_else(|_| without_tags(file))
                .ok();
            let mut guests = lock(&self.guests);
            let id = -(guests.len() as i64) - 1;
            let tags = tags.as_ref();
            guests.push(Listed {
                artists: tags.map(|t| t.artist_names.join(", ")).unwrap_or_default(),
                album: tags.and_then(|t| t.album_title.clone()).unwrap_or_default(),
                track: Track {
                    id,
                    path: path.clone(),
                    title: tags
                        .and_then(|t| t.title.clone())
                        .unwrap_or_else(|| name.into_owned()),
                    album_id: None,
                    track_number: None,
                    disc_number: 1,
                    duration_ms: tags.and_then(|t| t.duration_ms).map(|ms| ms as i64),
                    year: tags.and_then(|t| t.year),
                    cover_art_id: None,
                    start_offset_ms: 0,
                    liked: false,
                    bitrate: tags.and_then(|t| t.bitrate),
                    is_cue: false,
                    available: true,
                },
            });
            ids.push(id);
        }
        Ok(ids)
    }

    /// The album or artist page a track belongs to.
    pub fn related(&self, track: i64, artist: bool) -> Result<Option<Row>> {
        if artist {
            let grouping = self.settings.with(|s| s.artists_grouping);
            for (credited, _) in self.repo.track_artists_with_ids(track)? {
                let Some(id) = self
                    .repo
                    .listed_artist_for_credit(track, credited, grouping)?
                else {
                    continue;
                };
                let name = self.repo.artist_name(id)?;
                return Ok(name.map(|name| Row::new(Kind::Artist, id, name)));
            }
            return Ok(None);
        }
        let Some(album) = self.repo.track(track)?.and_then(|track| track.album_id) else {
            return Ok(None);
        };
        let albums = self.repo.albums()?;
        Ok(albums.iter().find(|row| row.id == album).map(album_row))
    }

    /// The header of a page.
    pub fn summary(&self, view: &View) -> Result<Summary> {
        let settings = self.settings.get();
        let tracks = match view {
            View::Album(id) => shown(self.repo.tracks_for_album(*id)?, false),
            View::Artist(id) => shown(
                self.repo.tracks_by_artist(*id, settings.artists_grouping)?,
                false,
            ),
            View::Genre(key) => {
                let (sort, heard) = (settings.genres_sort, heard_genres(&settings));
                let tracks = (self.repo).tracks_by_genre(key, sort, false, heard.as_ref())?;
                shown(tracks, false)
            }
            View::Playlist(id) => shown(
                self.repo.tracks_for_playlist(*id)?,
                settings.playlists_show_unavailable,
            ),
            View::Liked => shown(
                self.repo.liked_tracks()?,
                settings.playlists_show_unavailable,
            ),
            _ => Vec::new(),
        };
        let total = playlist_summary::total_ms(tracks.iter().map(|track| track.duration_ms));
        let mut summary = Summary {
            tracks: tracks.len(),
            detail: format!(
                "{} · {}",
                strings().n_tracks(tracks.len() as i64),
                playlist_summary::fmt_total(total)
            ),
            covers: playlist_summary::distinct_ids(
                tracks.iter().map(|track| track.cover_art_id),
                MOSAIC,
            ),
            ..Summary::default()
        };
        match view {
            View::Album(id) => {
                let albums = self.repo.albums()?;
                if let Some(album) = albums.iter().find(|album| album.id == *id) {
                    let row = album_row(album);
                    summary.title = row.title;
                    summary.covers = row.covers;
                    summary.subtitle = row.detail;
                    let tagged = HashMap::from([(*id, self.repo.album_genres(*id)?)]);
                    let genres = self.all_genres(tagged, Some(*id), &settings);
                    let genres = genres.get(id).map_or(String::new(), |all| all.join(", "));
                    for part in [row.trail, genres] {
                        if !part.is_empty() {
                            summary.detail = format!("{} · {part}", summary.detail);
                        }
                    }
                }
            }
            View::Artist(id) => {
                summary.title = self.repo.artist_name(*id)?.unwrap_or_default();
            }
            View::Playlist(id) => {
                let playlists = self.repo.playlists()?;
                if let Some(playlist) = playlists.iter().find(|playlist| playlist.id == *id) {
                    let row = playlist_row(playlist, &HashMap::new());
                    summary.title = row.title;
                    summary.flags = row.flags;
                    if playlist.cover_art_id.is_some() {
                        summary.covers = row.covers;
                    }
                }
            }
            View::Liked => summary.title = strings().tab_liked.to_string(),
            View::Genre(key) => {
                let genre = self
                    .rows(&View::Genres)?
                    .into_iter()
                    .find(|row| row.key == *key);
                summary.title = genre.map(|row| row.title).unwrap_or_default();
            }
            _ => {}
        }
        if matches!(view, View::Playlist(_) | View::Liked | View::Genre(_)) {
            let ids: Vec<i64> = tracks.iter().map(|track| track.id).collect();
            let artists = self.repo.track_artists_map(&ids)?;
            let names = ids
                .iter()
                .filter_map(|id| artists.get(id)?.first())
                .map(String::as_str);
            summary.subtitle = playlist_summary::top_names(names, 3).join(", ");
        }
        Ok(summary)
    }

    /// The loudness kept for a track, or a quick guess that is then kept.
    fn loudness(&self, id: i64, file: &TrackFile) -> Option<ReplayGain> {
        let stored = self.repo.loudness_values(LOUDNESS_VERSION).ok()?;
        if let Some(row) = stored.iter().find(|row| row.item_id == id) {
            let (lufs, peak) = (row.lufs, row.peak);
            return Some(loudness::Measurement { lufs, peak }.replay_gain());
        }
        if has_extension(&file.path, &SLOW_TO_SAMPLE) {
            return None;
        }
        let span = loudness::Span {
            start: Duration::from_millis(file.start_ms),
            length: file.duration_ms.map(Duration::from_millis),
        };
        let measured = std::panic::catch_unwind(|| {
            let mut decoder = audio_decoder::Decoder::open(&file.path).ok()?;
            loudness::quick(&mut decoder, span, Some(Instant::now() + LOUDNESS_BUDGET))
        });
        let estimate = measured.ok().flatten()?;
        let row = StoredLoudness {
            item_id: id,
            full: estimate.full,
            lufs: estimate.measurement.lufs,
            peak: estimate.measurement.peak,
        };
        if id > 0
            && let Err(error) = self.repo.save_loudness(LOUDNESS_VERSION, &row)
        {
            log::warn!("cannot keep a loudness: {error}");
        }
        Some(estimate.measurement.replay_gain())
    }

    /// A cover, or for the negative of an artist's id that artist's photo.
    pub fn cover(&self, id: i64, large: bool) -> Option<Vec<u8>> {
        if id < 0 {
            let name = self.repo.artist_name(-id).ok().flatten()?;
            return self.repo.artist_info(&name).ok().flatten()?.photo;
        }
        if large {
            self.repo.get_cover_art_large(id)
        } else {
            self.repo.get_cover_art_small(id)
        }
        .ok()
        .flatten()
    }

    /// The picture as it is in the file, for showing it across the whole screen.
    pub fn original_cover(&self, track: i64) -> Option<Vec<u8>> {
        let track = self.repo.track(track).ok().flatten()?;
        let source = self
            .repo
            .get_cover_art_source(track.cover_art_id?)
            .ok()
            .flatten();
        music_indexer::metadata::load_cover_from_source(source, Some(&track.path))
            .or_else(|| self.cover(track.cover_art_id?, true))
    }
}

/// Rows for the player, which knows tracks by id only.
impl Tracks for Library {
    fn source(&self, id: i64) -> Option<Source> {
        let track = self.find(id)?.track;
        if let Some(file) = track_file(&track).filter(|file| file.path.exists()) {
            return Some(Source::File(file));
        }
        // A file that went missing may be on a server, and a server's track in the cache.
        let places = self.repo.playback_locators(id).unwrap_or_default();
        let slice = track.duration_ms.filter(|_| track.is_cue);
        let duration_ms = slice.and_then(|ms| u64::try_from(ms).ok());
        let mut remote = Vec::new();
        for (place, start_ms) in places {
            let start_ms = u64::try_from(start_ms).unwrap_or(0);
            if let Some(path) = self.media.cached(Path::new(&place)).filter(|p| p.exists()) {
                return Some(Source::File(TrackFile {
                    path,
                    start_ms,
                    duration_ms,
                }));
            }
            if music_library::remote::parse(&place).is_some() {
                remote.push((place, start_ms));
            }
        }
        if remote.is_empty() {
            return track_file(&track).map(Source::File);
        }
        let connection = self.connection.clone();
        let only_torrents = remote.iter().all(|(place, _)| {
            music_library::remote::parse(place)
                .is_some_and(|reference| self.media.is_torrent(reference.source_id))
        });
        let held = self.connection.clone();
        Some(Source::Remote(RemoteTrack {
            places: remote,
            duration_ms,
            media: self.media.clone(),
            connected: Arc::new(move || connection.is_up()),
            held: Arc::new(move || held.torrents_held().filter(|_| only_torrents)),
        }))
    }

    fn look_ahead(&self, current: i64, next: i64) {
        // One download at a time: what is heard now comes first.
        if !self.connection.is_up() || matches!(self.source(current), Some(Source::Remote(_))) {
            return;
        }
        let Some(Source::Remote(track)) = self.source(next) else {
            return;
        };
        let Some((place, _)) = track.places.into_iter().next() else {
            return;
        };
        let reference = music_library::remote::parse(&place);
        if reference.is_some_and(|reference| !self.media.is_downloading(&reference)) {
            let media = self.media.clone();
            aside(move || media.prefetch(&place));
        }
    }

    fn length_ms(&self, id: i64) -> u64 {
        let length = self.find(id).and_then(|listed| listed.track.duration_ms);
        length.and_then(|ms| u64::try_from(ms).ok()).unwrap_or(0)
    }

    fn continues(&self, current: i64, next: i64) -> bool {
        match (self.find(current), self.find(next)) {
            (Some(current), Some(next)) => {
                app_core::crossfade::continues_album(&current.track, &next.track)
            }
            _ => false,
        }
    }

    fn measured_gain(&self, id: i64, file: &TrackFile) -> Option<ReplayGain> {
        self.loudness(id, file)
    }
}

fn shown(mut tracks: Vec<Track>, unavailable: bool) -> Vec<Track> {
    tracks.retain(|track| track.available || unavailable);
    tracks
}

fn mosaic(covers: Option<&Vec<i64>>) -> Vec<i64> {
    covers.map_or(Vec::new(), |ids| ids.iter().take(MOSAIC).copied().collect())
}

fn year_of(album: &AlbumSummary) -> String {
    let year = album.year.filter(|year| *year > 0);
    year.map(|year| year.to_string()).unwrap_or_default()
}

fn album_row(album: &AlbumSummary) -> Row {
    let title = if album.id == NO_METADATA_ALBUM_ID || album.title.is_empty() {
        strings().no_metadata.to_string()
    } else {
        album.title.clone()
    };
    let mut row = Row::new(Kind::Album, album.id, title);
    row.covers.extend(album.cover_art_id);
    row.detail = album.artist_name.clone();
    row.trail = year_of(album);
    row
}

fn playlist_row(playlist: &PlaylistSummary, covers: &HashMap<i64, Vec<i64>>) -> Row {
    let mut row = Row::new(Kind::Playlist, playlist.id, playlist.name.as_str());
    row.detail = strings().n_tracks(playlist.track_count);
    row.covers = match playlist.cover_art_id {
        Some(cover) => vec![cover],
        None => mosaic(covers.get(&playlist.id)),
    };
    let styled = playlist.theme_override.is_some() || playlist.spectrum_override.is_some();
    let marks = [
        (playlist.pinned, rows::PINNED),
        (playlist.file_path.is_some(), rows::FROM_FILE),
        (styled, rows::STYLED),
    ];
    row.flags
        .extend(marks.iter().filter(|(on, _)| *on).map(|(_, flag)| flag));
    row
}

fn pick(query: &str, rows: Vec<Row>, name: impl Fn(&Row) -> String) -> Vec<Row> {
    let rows: Vec<Row> = rows
        .into_iter()
        .filter(|row| row.kind != Kind::Header)
        .collect();
    let order = matching(
        query,
        rows.iter().enumerate().map(|(at, row)| (at, name(row))),
    );
    order
        .into_iter()
        .take(SEARCH_LIMIT)
        .map(|at| rows[at].clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream::tests::{scratch_dir, write_ramp};
    use online::remote_media::CacheStore;

    struct Setup {
        library: Library,
        root: PathBuf,
    }

    impl Setup {
        fn new(name: &str) -> Self {
            let root = scratch_dir(name);
            let database = root.join("db").join("library.db");
            let _ = std::fs::remove_file(&database);
            let _ = std::fs::remove_file(root.join("settings.json"));
            let settings = Arc::new(Store::open(&root, "{}"));
            Self {
                library: Library::open(
                    &database,
                    settings,
                    RemoteMedia::with_cache(CacheStore::new(root.join("media"))),
                    Connection::default(),
                )
                .unwrap(),
                root,
            }
        }

        fn file(&self, name: &str) -> MediaFile {
            let path = self.root.join(name);
            write_ramp(&path, 8_000, 0, 800);
            MediaFile {
                path: path.to_string_lossy().into_owned(),
                modified: 1,
                size: 1,
            }
        }

        fn root(&self) -> Vec<String> {
            vec![self.root.to_string_lossy().into_owned()]
        }

        fn titles(&self, view: &View) -> Vec<String> {
            let rows = self.library.rows(view).unwrap();
            rows.into_iter().map(|row| row.title).collect()
        }
    }

    const BY_TITLE: View = View::Tracks;

    #[test]
    fn a_scan_follows_the_files_and_skips_unchanged_ones() {
        let setup = Setup::new("scan");
        let (a, b) = (setup.file("alpha.wav"), setup.file("beta.wav"));
        let both = vec![a.clone(), b];
        assert_eq!(
            setup.library.scan(&setup.root(), both.clone()),
            Scanned::Changed
        );
        assert_eq!(setup.titles(&BY_TITLE).len(), 2);
        assert_eq!(setup.library.scan(&setup.root(), both), Scanned::Unchanged);
        assert_eq!(setup.library.scan(&setup.root(), vec![a]), Scanned::Changed);
        assert_eq!(setup.titles(&BY_TITLE).len(), 1);
    }

    #[test]
    fn a_removed_card_hides_its_tracks_until_it_is_back() {
        let setup = Setup::new("card");
        let files = vec![setup.file("card.wav")];
        setup.library.scan(&setup.root(), files.clone());
        let id = setup.library.rows(&BY_TITLE).unwrap()[0].id;
        setup.library.repo().set_liked(id, true).unwrap();

        assert_eq!(setup.library.scan(&[], Vec::new()), Scanned::Changed);
        assert!(setup.titles(&BY_TITLE).is_empty());

        setup.library.scan(&setup.root(), files);
        assert_eq!(setup.library.rows(&View::Liked).unwrap()[0].id, id);
    }

    #[test]
    fn search_groups_what_it_finds() {
        let setup = Setup::new("search");
        let files = vec![setup.file("Morning Song.wav"), setup.file("Evening.wav")];
        setup.library.scan(&setup.root(), files.clone());
        let id = setup.library.rows(&BY_TITLE).unwrap()[0].id;
        let Some(Source::File(file)) = setup.library.source(id) else {
            panic!("no file");
        };
        assert!(files.iter().any(|f| Path::new(&f.path) == file.path));
        let found = setup.titles(&View::Search("SONG mrning".into()));
        assert_eq!(found[found.len() - 2], "All tracks");
        assert!(setup.titles(&View::Search("  ".into())).is_empty());
        assert!(setup.titles(&View::Search("nothing".into())).is_empty());
    }

    #[test]
    fn a_closed_list_is_empty() {
        let setup = Setup::new("lists");
        let handle = setup.library.open_list(vec![Row::header("x")]);
        assert_eq!(setup.library.list(handle).len(), 1);
        setup.library.close_list(handle);
        assert!(setup.library.list(handle).is_empty());
    }
}
