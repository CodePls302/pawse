//! The catalogue: filling it from what Android lets the app see, and listing it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use music_indexer::ingest::{settle_derived_rows, to_scan_track};
use music_indexer::{AUDIO_EXTENSIONS, CUE_EXTENSIONS, ScanEvent, SourceSet};
use music_library::{
    AllTracksSort, ArtistGrouping, LibraryRepository, LocalFolder, Result, SqliteLibrary, Track,
};

use crate::rows::{Kind, Row, count, duration};
use crate::stream::TrackFile;

const GROUPING: ArtistGrouping = ArtistGrouping::AlbumArtist;
const SEARCH_LIMIT: usize = 200;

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
    Tracks(AllTracksSort),
    Albums,
    Artists,
    Playlists,
    Album(i64),
    Artist(i64),
    Playlist(i64),
    Liked,
    Search(String),
}

/// Every track once, ready to be searched, shown or played. Built on first use and kept
/// through a scan, which empties the tables it refills: playback must not notice.
struct Catalog {
    rows: Vec<Row>,
    files: Vec<Option<TrackFile>>,
    lengths: Vec<i64>,
    haystacks: Vec<String>,
    by_id: HashMap<i64, usize>,
}

pub struct Library {
    repo: SqliteLibrary,
    lists: Mutex<HashMap<i64, Arc<Vec<Row>>>>,
    last_list: AtomicI64,
    catalog: Mutex<Option<Arc<Catalog>>>,
    scanned: AtomicUsize,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn has_extension(path: &str, known: &[&str]) -> bool {
    Path::new(path)
        .extension()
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

impl Library {
    pub fn open(database: &Path) -> Result<Self> {
        Ok(Self {
            repo: SqliteLibrary::open_at(database)?,
            lists: Mutex::default(),
            last_list: AtomicI64::new(0),
            catalog: Mutex::default(),
            scanned: AtomicUsize::new(0),
        })
    }

    pub fn repo(&self) -> &SqliteLibrary {
        &self.repo
    }

    /// Tracks read so far by the scan in progress.
    pub fn progress(&self) -> usize {
        self.scanned.load(Ordering::Relaxed)
    }

    /// Bring the catalogue in line with `files`. `roots` are the storage volumes mounted
    /// now; tracks on a volume that is gone are hidden, not forgotten.
    pub fn scan(&self, roots: &[String], files: Vec<MediaFile>) -> Scanned {
        self.scanned.store(0, Ordering::Relaxed);
        match self.scan_files(roots, files) {
            Ok(false) => Scanned::Unchanged,
            Ok(true) => {
                *lock(&self.catalog) = None;
                Scanned::Changed
            }
            Err(error) => {
                log::error!("scan failed: {error}");
                Scanned::Failed
            }
        }
    }

    fn scan_files(&self, roots: &[String], files: Vec<MediaFile>) -> Result<bool> {
        let pick = |known: &[&str]| -> Vec<PathBuf> {
            files
                .iter()
                .filter(|file| has_extension(&file.path, known))
                .map(|file| PathBuf::from(&file.path))
                .collect()
        };
        let sources = SourceSet {
            cue_files: pick(CUE_EXTENSIONS),
            audio_files: pick(AUDIO_EXTENSIONS),
            playlist_files: Vec::new(),
            fingerprint: music_indexer::fingerprint(
                files
                    .into_iter()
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
            return Ok(false);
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
                    log::warn!("cannot index {}: {error}", path.display());
                }
                ScanEvent::Complete => completed = true,
            }
        }
        if parser.join().is_err() || !completed {
            return Err(music_library::LibraryError::InvalidData(
                "indexing stopped early".into(),
            ));
        }
        session.finish()?;
        settle_derived_rows(&self.repo, "scan");
        self.repo.set_scan_meta(&fingerprint, &folders_key)?;
        self.repo.maintain_storage()?;
        Ok(true)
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

    pub fn track_file(&self, id: i64) -> Option<TrackFile> {
        let catalog = self.catalog().ok()?;
        catalog.files[*catalog.by_id.get(&id)?].clone()
    }

    pub fn length_ms(&self, id: i64) -> i64 {
        self.catalog()
            .ok()
            .and_then(|catalog| catalog.lengths.get(*catalog.by_id.get(&id)?).copied())
            .unwrap_or(0)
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
        match view {
            View::Tracks(sort) => {
                let tracks = self.repo.all_tracks_sorted(*sort, sort.default_desc())?;
                self.track_rows(tracks, false)
            }
            View::Albums => self.album_rows(None),
            View::Artists => Ok(self
                .repo
                .artists(GROUPING)?
                .into_iter()
                .map(|artist| {
                    let mut row = Row::new(Kind::Artist, artist.id, artist.name);
                    row.detail = count(artist.track_count, "track");
                    row
                })
                .collect::<Vec<_>>())
            .and_then(|rows| self.with_artist_covers(rows)),
            View::Playlists => self.playlist_rows(),
            View::Album(id) => self.track_rows(self.repo.tracks_for_album(*id)?, true),
            View::Artist(id) => {
                let mut rows = self.album_rows(Some(*id))?;
                let tracks = self.repo.tracks_by_artist(*id, GROUPING)?;
                if !rows.is_empty() {
                    rows.insert(0, Row::header("Albums"));
                    rows.push(Row::header("Tracks"));
                }
                rows.extend(self.track_rows(tracks, false)?);
                Ok(rows)
            }
            View::Playlist(id) => self.track_rows(self.repo.tracks_for_playlist(*id)?, false),
            View::Liked => self.track_rows(self.repo.liked_tracks()?, false),
            View::Search(query) => self.search(query),
        }
    }

    fn track_rows(&self, mut tracks: Vec<Track>, numbered: bool) -> Result<Vec<Row>> {
        tracks.retain(|track| track.available);
        let ids: Vec<i64> = tracks.iter().map(|track| track.id).collect();
        let mut artists = self.repo.track_artists_map(&ids)?;
        let discs = tracks.iter().map(|t| t.disc_number).max().unwrap_or(1) > 1;
        Ok(tracks
            .into_iter()
            .map(|track| {
                let mut row = Row::new(Kind::Track, track.id, track.title);
                row.detail = artists.remove(&track.id).unwrap_or_default().join(", ");
                row.cover = track.cover_art_id.unwrap_or(0);
                row.trail = track.duration_ms.map(duration).unwrap_or_default();
                if numbered {
                    row.lead = match track.track_number {
                        Some(number) if discs => format!("{}·{number}", track.disc_number),
                        Some(number) => number.to_string(),
                        None => "·".to_string(),
                    };
                }
                row
            })
            .collect())
    }

    fn album_rows(&self, artist: Option<i64>) -> Result<Vec<Row>> {
        Ok(self
            .repo
            .albums()?
            .into_iter()
            .filter(|album| artist.is_none() || album.artist_id == artist)
            .map(|album| {
                let year = album.year.map(|year| year.to_string()).unwrap_or_default();
                let title = if album.title.is_empty() {
                    "Unknown album".to_string()
                } else {
                    album.title
                };
                let mut row = Row::new(Kind::Album, album.id, title);
                row.cover = album.cover_art_id.unwrap_or(0);
                if artist.is_some() {
                    row.detail = year;
                } else {
                    row.detail = album.artist_name;
                    row.trail = year;
                }
                row
            })
            .collect())
    }

    fn with_artist_covers(&self, mut rows: Vec<Row>) -> Result<Vec<Row>> {
        let covers = self.repo.artist_album_covers(GROUPING)?;
        for row in &mut rows {
            row.cover = covers
                .get(&row.id)
                .and_then(|covers| covers.first())
                .copied()
                .unwrap_or(0);
        }
        Ok(rows)
    }

    fn playlist_rows(&self) -> Result<Vec<Row>> {
        let mut liked = Row::new(Kind::Liked, 0, "Liked");
        liked.detail = count(self.repo.liked_tracks()?.len() as i64, "track");
        let covers = self.repo.playlist_cover_ids()?;
        let mut rows = vec![liked];
        rows.extend(self.repo.playlists()?.into_iter().map(|playlist| {
            let mut row = Row::new(Kind::Playlist, playlist.id, playlist.name);
            row.detail = count(playlist.track_count, "track");
            row.cover = playlist
                .cover_art_id
                .or_else(|| covers.get(&playlist.id)?.first().copied())
                .unwrap_or(0);
            row
        }));
        Ok(rows)
    }

    fn catalog(&self) -> Result<Arc<Catalog>> {
        if let Some(catalog) = lock(&self.catalog).as_ref() {
            return Ok(Arc::clone(catalog));
        }
        let mut tracks = self.repo.all_tracks()?;
        tracks.retain(|track| track.available);
        let files = tracks.iter().map(track_file).collect();
        let lengths = tracks.iter().map(|t| t.duration_ms.unwrap_or(0)).collect();
        let ids: Vec<i64> = tracks.iter().map(|track| track.id).collect();
        let mut albums = self.repo.track_albums_map(&ids)?;
        let rows = self.track_rows(tracks, false)?;
        let catalog = Arc::new(Catalog {
            haystacks: rows
                .iter()
                .map(|row| {
                    let album = albums.remove(&row.id).unwrap_or_default();
                    format!("{} {} {album}", row.title, row.detail).to_lowercase()
                })
                .collect(),
            by_id: rows
                .iter()
                .enumerate()
                .map(|(i, row)| (row.id, i))
                .collect(),
            rows,
            files,
            lengths,
        });
        *lock(&self.catalog) = Some(Arc::clone(&catalog));
        Ok(catalog)
    }

    fn search(&self, query: &str) -> Result<Vec<Row>> {
        let query = query.to_lowercase();
        let terms: Vec<&str> = query.split_whitespace().collect();
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let hit = |hay: &str| terms.iter().all(|term| hay.contains(term));
        let named = |rows: Vec<Row>| -> Vec<Row> {
            rows.into_iter()
                .filter(|row| hit(&row.title.to_lowercase()))
                .take(SEARCH_LIMIT)
                .collect()
        };
        let catalog = self.catalog()?;
        let tracks = catalog
            .rows
            .iter()
            .zip(&catalog.haystacks)
            .filter(|(_, hay)| hit(hay))
            .map(|(row, _)| row.clone())
            .take(SEARCH_LIMIT)
            .collect();
        let mut found = Vec::new();
        for (title, rows) in [
            ("Artists", named(self.rows(&View::Artists)?)),
            ("Albums", named(self.album_rows(None)?)),
            ("Tracks", tracks),
        ] {
            if !rows.is_empty() {
                found.push(Row::header(title));
                found.extend(rows);
            }
        }
        Ok(found)
    }

    /// One row per id, in order; tracks the library lost keep their slot.
    pub fn rows_for(&self, ids: &[i64]) -> Result<Vec<Row>> {
        let catalog = self.catalog()?;
        Ok(ids
            .iter()
            .map(|id| {
                catalog.by_id.get(id).map_or_else(
                    || Row::new(Kind::Track, *id, "Unavailable"),
                    |&index| catalog.rows[index].clone(),
                )
            })
            .collect())
    }

    pub fn known_tracks(&self) -> Result<HashSet<i64>> {
        Ok(self.catalog()?.by_id.keys().copied().collect())
    }

    /// The album or artist page a track belongs to.
    pub fn related(&self, track: i64, artist: bool) -> Result<Option<Row>> {
        if artist {
            for (credited, _) in self.repo.track_artists_with_ids(track)? {
                let Some(id) = self
                    .repo
                    .listed_artist_for_credit(track, credited, GROUPING)?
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
        Ok(self
            .album_rows(None)?
            .into_iter()
            .find(|row| row.id == album))
    }

    pub fn cover(&self, id: i64, large: bool) -> Option<Vec<u8>> {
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream::tests::{scratch_dir, write_ramp};

    struct Setup {
        library: Library,
        root: PathBuf,
    }

    impl Setup {
        fn new(name: &str) -> Self {
            let root = scratch_dir(name);
            let database = root.join("db").join("library.db");
            let _ = std::fs::remove_file(&database);
            Self {
                library: Library::open(&database).unwrap(),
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

    const BY_TITLE: View = View::Tracks(AllTracksSort::Title);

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
        let file = setup.library.track_file(id).unwrap();
        assert!(files.iter().any(|f| Path::new(&f.path) == file.path));
        let found = setup.titles(&View::Search("SONG morn".into()));
        assert_eq!(found[0], "Tracks");
        assert_eq!(found.len(), 2);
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
