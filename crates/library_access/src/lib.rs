//! The library as readers outside the app see it: the web remote, and the desktop's views that
//! load covers and lyrics off the main thread.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use app_core::settings::{AlbumsSort, ArtistsSort};
use app_core::view_order::{self, AlbumKey, ArtistKey};
use music_library::{ArtistGrouping, LibraryRepository};
use online::lyrics_fetch::FetchGate;

/// The settings that decide what a reader gets to see. They can change while it is in use.
#[derive(Default)]
pub struct AccessPrefs {
    artists_grouping: AtomicU8,
    online: AtomicBool,
    prefer_web: AtomicBool,
}

impl AccessPrefs {
    pub fn new(grouping: ArtistGrouping) -> Self {
        let prefs = Self::default();
        prefs.set_grouping(grouping);
        prefs
    }

    pub fn grouping(&self) -> ArtistGrouping {
        match self.artists_grouping.load(Ordering::Relaxed) {
            1 => ArtistGrouping::AlbumArtist,
            _ => ArtistGrouping::TrackArtist,
        }
    }

    pub fn set_grouping(&self, grouping: ArtistGrouping) {
        let code = match grouping {
            ArtistGrouping::TrackArtist => 0,
            ArtistGrouping::AlbumArtist => 1,
        };
        self.artists_grouping.store(code, Ordering::Relaxed);
    }

    /// Whether to look for lyrics on the internet, and to prefer those. `true` if that changed
    /// anything.
    pub fn set_lyrics(&self, online: bool, prefer_web: bool) -> bool {
        let was_online = self.online.swap(online, Ordering::Relaxed);
        let preferred = self.prefer_web.swap(prefer_web, Ordering::Relaxed);
        was_online != online || preferred != prefer_web
    }
}

/// Reads the library on whatever thread asks.
#[derive(Clone)]
pub struct LibraryAccess {
    repo: Arc<dyn LibraryRepository>,
    prefs: Arc<AccessPrefs>,
    fetch_gate: Arc<FetchGate>,
    media: Option<online::remote_media::RemoteMedia>,
}

impl LibraryAccess {
    pub fn new(
        repo: Arc<dyn LibraryRepository>,
        prefs: Arc<AccessPrefs>,
        fetch_gate: Arc<FetchGate>,
    ) -> Self {
        Self {
            repo,
            prefs,
            fetch_gate,
            media: None,
        }
    }

    pub fn cover_large(&self, id: i64) -> Option<Vec<u8>> {
        self.repo.get_cover_art_large(id).ok().flatten()
    }

    pub fn with_remote_media(mut self, media: online::remote_media::RemoteMedia) -> Self {
        self.media = Some(media);
        self
    }

    fn server_lyrics(&self, track_id: i64) -> Option<String> {
        let media = self.media.as_ref()?;
        let track = self.repo.track(track_id).ok().flatten()?;
        if !track.is_remote() {
            return None;
        }
        match media.lyrics(&track.path) {
            Ok(found) => found.map(|found| lyrics::to_lrc(&found)),
            Err(e) => {
                log::warn!("server lyrics for track {track_id} failed: {e:?}");
                None
            }
        }
    }
}

impl pawse_remote::LibraryReader for LibraryAccess {
    fn cover(&self, id: i64, size: pawse_remote::CoverSize) -> Option<Vec<u8>> {
        let result = match size {
            pawse_remote::CoverSize::Small => self.repo.get_cover_art_small(id),
            pawse_remote::CoverSize::Large => self.repo.get_cover_art_large(id),
        };
        result.ok().flatten()
    }

    fn cover_original(&self, id: i64) -> Option<(Vec<u8>, String)> {
        let source = self.repo.get_cover_art_source(id).ok().flatten();
        let track_path = self.repo.get_track_path_for_cover(id).ok().flatten();
        match music_indexer::metadata::load_cover_from_source(source, track_path.as_deref()) {
            Some(bytes) => Some(transcode_web_cover(bytes)),
            None => self
                .repo
                .get_cover_art_large(id)
                .ok()
                .flatten()
                .map(|bytes| (bytes, "image/jpeg".to_string())),
        }
    }

    fn artists(
        &self,
        sort: pawse_remote::ArtistSort,
        desc: bool,
    ) -> Vec<pawse_remote::ArtistEntry> {
        let grouping = self.prefs.grouping();
        let covers = self.repo.artist_album_covers(grouping).unwrap_or_default();
        let artists = self.repo.artists(grouping).unwrap_or_default();
        let keys: Vec<ArtistKey> = artists.iter().map(ArtistKey::of).collect();
        let sort = match sort {
            pawse_remote::ArtistSort::Name => ArtistsSort::Name,
            pawse_remote::ArtistSort::Tracks => ArtistsSort::Tracks,
        };
        let order = view_order::order_artists(&keys, sort, desc);
        in_order(artists, &order)
            .into_iter()
            .map(|artist| pawse_remote::ArtistEntry {
                id: artist.id,
                name: artist.name,
                track_count: artist.track_count,
                cover_ids: covers
                    .get(&artist.id)
                    .into_iter()
                    .flatten()
                    .take(4)
                    .copied()
                    .collect(),
            })
            .collect()
    }

    fn artist_detail(&self, artist_id: i64, full: bool) -> Option<pawse_remote::ArtistDetail> {
        let name = if artist_id == music_library::NO_METADATA_ARTIST_ID {
            String::new()
        } else {
            self.repo.artist_name(artist_id).ok().flatten()?
        };
        let grouping = self.prefs.grouping();
        let base = self
            .repo
            .tracks_by_artist(artist_id, grouping)
            .unwrap_or_default();
        let partial = partial_albums(&*self.repo, &base);
        let tracks = if full {
            expand_partial_albums(&*self.repo, base, &partial)
        } else {
            base
        };
        Some(pawse_remote::ArtistDetail {
            id: artist_id,
            name,
            has_partial: !partial.is_empty(),
            albums: group_artist_albums(&*self.repo, &tracks, &partial),
        })
    }

    fn albums(&self, sort: pawse_remote::AlbumSort, desc: bool) -> Vec<pawse_remote::AlbumEntry> {
        let albums = self.repo.albums().unwrap_or_default();
        let keys: Vec<AlbumKey> = albums.iter().map(AlbumKey::of).collect();
        let sort = match sort {
            pawse_remote::AlbumSort::Artist => AlbumsSort::Artist,
            pawse_remote::AlbumSort::Title => AlbumsSort::Title,
            pawse_remote::AlbumSort::Year => AlbumsSort::Year,
        };
        let order = view_order::order_albums(&keys, sort, desc);
        in_order(albums, &order)
            .into_iter()
            .map(|album| pawse_remote::AlbumEntry {
                id: album.id,
                title: album.title,
                artist: album.artist_name,
                year: album.year.filter(|y| *y > 0),
                cover_id: album.cover_art_id,
            })
            .collect()
    }

    fn album_detail(&self, album_id: i64) -> Option<pawse_remote::AlbumDetail> {
        let album = self
            .repo
            .albums()
            .unwrap_or_default()
            .into_iter()
            .find(|a| a.id == album_id)?;
        let tracks = self.repo.tracks_for_album(album_id).unwrap_or_default();
        Some(pawse_remote::AlbumDetail {
            id: album.id,
            title: album.title,
            artist: album.artist_name,
            year: album.year.filter(|y| *y > 0),
            cover_id: album.cover_art_id,
            tracks: tracks.iter().map(to_album_track).collect(),
        })
    }

    fn playlists(&self) -> Vec<pawse_remote::PlaylistEntry> {
        self.repo
            .playlists()
            .unwrap_or_default()
            .into_iter()
            .map(|p| pawse_remote::PlaylistEntry {
                id: p.id,
                name: p.name,
                track_count: p.track_count,
            })
            .collect()
    }

    fn playlist_detail(&self, playlist_id: i64) -> Option<pawse_remote::PlaylistDetail> {
        let name = self
            .repo
            .playlists()
            .unwrap_or_default()
            .into_iter()
            .find(|p| p.id == playlist_id)?
            .name;
        let tracks = self
            .repo
            .tracks_for_playlist(playlist_id)
            .unwrap_or_default();
        Some(pawse_remote::PlaylistDetail {
            id: playlist_id,
            name,
            tracks: to_playlist_tracks(&*self.repo, tracks),
        })
    }

    fn liked(&self) -> Vec<pawse_remote::PlaylistTrack> {
        let tracks = self.repo.liked_tracks().unwrap_or_default();
        to_playlist_tracks(&*self.repo, tracks)
    }

    fn lyrics(&self, track_id: i64) -> pawse_remote::TrackLyrics {
        use music_library::lyrics_source;
        let online = self.prefs.online.load(Ordering::Relaxed);
        let prefer_web = self.prefs.prefer_web.load(Ordering::Relaxed);
        let mut variants = online::lyrics_fetch::variants(&*self.repo, track_id);
        if !online {
            variants.retain(|v| v.source != lyrics_source::WEB);
        }
        let web_unknown = !variants.iter().any(|v| v.source == lyrics_source::WEB);
        let stored = lyrics_source::choices(&variants, prefer_web)
            .first()
            .map(|v| (v.text.clone(), lyrics_source::rank(&v.source, prefer_web)));
        let server_rank = lyrics_source::rank(lyrics_source::SERVER, prefer_web);
        let from_server = stored
            .as_ref()
            .is_none_or(|(_, rank)| *rank > server_rank)
            .then(|| self.server_lyrics(track_id))
            .flatten();
        let text = from_server.or(stored.map(|(text, _)| text));
        let searchable = online && web_unknown && (text.is_none() || prefer_web);
        let searching = self.fetch_gate.searching(track_id);
        pawse_remote::TrackLyrics {
            text,
            searchable,
            searching,
        }
    }
}

fn in_order<T>(items: Vec<T>, order: &[usize]) -> Vec<T> {
    let mut slots: Vec<Option<T>> = items.into_iter().map(Some).collect();
    order.iter().filter_map(|&ix| slots[ix].take()).collect()
}

fn to_album_track(track: &music_library::Track) -> pawse_remote::AlbumTrack {
    pawse_remote::AlbumTrack {
        id: track.id,
        title: track.title.clone(),
        track_number: track.track_number,
        disc_number: track.disc_number,
        duration_ms: track.duration_ms.unwrap_or(0).max(0) as u64,
    }
}

fn to_playlist_tracks(
    repo: &dyn LibraryRepository,
    tracks: Vec<music_library::Track>,
) -> Vec<pawse_remote::PlaylistTrack> {
    let ids: Vec<i64> = tracks.iter().map(|t| t.id).collect();
    let artists = repo.track_artists_map(&ids).unwrap_or_default();
    tracks
        .into_iter()
        .map(|t| pawse_remote::PlaylistTrack {
            id: t.id,
            title: t.title,
            artist: artists.get(&t.id).and_then(|a| a.first().cloned()),
            cover_id: t.cover_art_id,
            duration_ms: t.duration_ms.unwrap_or(0).max(0) as u64,
        })
        .collect()
}

/// The albums of which `tracks` are only some.
pub fn partial_albums(
    repo: &dyn LibraryRepository,
    tracks: &[music_library::Track],
) -> HashSet<i64> {
    let totals = repo.album_track_counts().unwrap_or_default();
    let mut counts: HashMap<i64, i64> = HashMap::new();
    for track in tracks {
        if let Some(album_id) = track.album_id {
            *counts.entry(album_id).or_default() += 1;
        }
    }
    counts
        .into_iter()
        .filter(|(album_id, mine)| totals.get(album_id).copied().unwrap_or(0) > *mine)
        .map(|(album_id, _)| album_id)
        .collect()
}

fn expand_partial_albums(
    repo: &dyn LibraryRepository,
    tracks: Vec<music_library::Track>,
    partial: &HashSet<i64>,
) -> Vec<music_library::Track> {
    if partial.is_empty() {
        return tracks;
    }
    let mut combined = Vec::new();
    let mut i = 0;
    while i < tracks.len() {
        let album_id = tracks[i].album_id;
        let mut j = i;
        while j < tracks.len() && tracks[j].album_id == album_id {
            j += 1;
        }
        match album_id {
            Some(aid) if partial.contains(&aid) => {
                combined.extend(repo.tracks_for_album(aid).unwrap_or_default())
            }
            _ => combined.extend_from_slice(&tracks[i..j]),
        }
        i = j;
    }
    combined
}

/// What an artist's page shows: their tracks, or the whole of every album they are on.
pub fn artist_display_tracks(
    repo: &dyn LibraryRepository,
    artist_id: i64,
    full: bool,
    grouping: ArtistGrouping,
) -> Vec<music_library::Track> {
    let base = repo
        .tracks_by_artist(artist_id, grouping)
        .unwrap_or_default();
    if !full {
        return base;
    }
    let partial = partial_albums(repo, &base);
    expand_partial_albums(repo, base, &partial)
}

fn group_artist_albums(
    repo: &dyn LibraryRepository,
    tracks: &[music_library::Track],
    partial: &HashSet<i64>,
) -> Vec<pawse_remote::ArtistAlbum> {
    let mut albums: Vec<pawse_remote::ArtistAlbum> = Vec::new();
    for track in tracks {
        let item = to_album_track(track);
        if let Some(last) = albums.last_mut()
            && last.album_id == track.album_id
        {
            last.tracks.push(item);
            continue;
        }
        let title = track
            .album_id
            .and_then(|id| repo.album_title(id).ok().flatten())
            .unwrap_or_default();
        albums.push(pawse_remote::ArtistAlbum {
            album_id: track.album_id,
            title,
            year: track.year,
            cover_id: track.cover_art_id,
            partial: track
                .album_id
                .map(|id| partial.contains(&id))
                .unwrap_or(false),
            tracks: vec![item],
        });
    }
    albums
}

const WEB_COVER_MAX: u32 = 1440;
const WEB_COVER_QUALITY: u8 = 90;

fn transcode_web_cover(bytes: Vec<u8>) -> (Vec<u8>, String) {
    let original_type = cover_content_type(&bytes).to_string();
    let dims = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .ok()
        .and_then(|r| r.into_dimensions().ok());

    if let Some((w, h)) = dims
        && w <= WEB_COVER_MAX
        && h <= WEB_COVER_MAX
    {
        return (bytes, original_type);
    }

    let Ok(img) = image::load_from_memory(&bytes) else {
        return (bytes, original_type);
    };
    let rgb = img
        .resize(
            WEB_COVER_MAX,
            WEB_COVER_MAX,
            image::imageops::FilterType::Lanczos3,
        )
        .into_rgb8();
    let mut out = std::io::Cursor::new(Vec::new());
    let ok = {
        let mut encoder =
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, WEB_COVER_QUALITY);
        encoder.encode_image(&rgb).is_ok()
    };
    if ok {
        (out.into_inner(), "image/jpeg".to_string())
    } else {
        (bytes, original_type)
    }
}

fn cover_content_type(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0xFF, 0xD8]) {
        "image/jpeg"
    } else if bytes.starts_with(b"\x89PNG") {
        "image/png"
    } else if bytes.len() > 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else if bytes.starts_with(b"GIF8") {
        "image/gif"
    } else if bytes.starts_with(b"BM") {
        "image/bmp"
    } else {
        "application/octet-stream"
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicU64;

    use music_library::{NewTrack, SqliteLibrary};
    use online::lyrics_fetch::LyricsAccess;

    use super::*;

    #[test]
    fn the_remote_grouping_mirror_round_trips() {
        for grouping in [ArtistGrouping::TrackArtist, ArtistGrouping::AlbumArtist] {
            let prefs = AccessPrefs::new(grouping);
            assert_eq!(prefs.grouping(), grouping);
        }
    }

    #[test]
    fn the_remote_reader_follows_the_configured_grouping() {
        use pawse_remote::LibraryReader;

        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let folder = std::env::temp_dir().join(format!(
            "pawse-remote-grouping-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&folder).unwrap();
        let repo = SqliteLibrary::open_at(folder.join("library.db")).unwrap();

        let headliner = repo.upsert_artist("Headliner").unwrap();
        let guest = repo.upsert_artist("Guest").unwrap();
        let album = repo.upsert_album("Record", Some(2020), None).unwrap();
        let track = repo
            .upsert_track(
                &NewTrack {
                    path: "/m/01.flac".into(),
                    title: Some("Song".into()),
                    album_title: Some("Record".into()),
                    artist_names: vec!["Guest".into()],
                    track_number: Some(1),
                    disc_number: Some(1),
                    ..Default::default()
                },
                Some(album),
                &[(guest, 0)],
            )
            .unwrap();
        repo.set_track_album_artists(track, &[(headliner, 0)])
            .unwrap();
        repo.resolve_album_artists().unwrap();

        let access = LibraryAccess {
            repo: Arc::new(repo),
            prefs: Arc::new(AccessPrefs::new(ArtistGrouping::AlbumArtist)),
            fetch_gate: Arc::default(),
            media: None,
        };
        let names = |access: &LibraryAccess| {
            let mut names: Vec<String> = access
                .artists(pawse_remote::ArtistSort::Name, false)
                .into_iter()
                .map(|a| a.name)
                .collect();
            names.sort();
            names
        };

        assert_eq!(names(&access), vec!["Headliner".to_string()]);
        assert_eq!(
            access.artist_detail(headliner, false).unwrap().albums.len(),
            1
        );

        access.prefs.set_grouping(ArtistGrouping::TrackArtist);
        assert_eq!(
            names(&access),
            vec!["Guest".to_string()],
            "flipping the setting re-points the remote without rebuilding it"
        );
        assert!(
            access
                .artist_detail(headliner, false)
                .unwrap()
                .albums
                .is_empty()
        );

        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_remote_reader_picks_lyrics_like_the_panel() {
        use music_library::lyrics_source;
        use pawse_remote::LibraryReader;

        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let folder = std::env::temp_dir().join(format!(
            "pawse-remote-lyrics-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&folder).unwrap();
        let repo = SqliteLibrary::open_at(folder.join("library.db")).unwrap();
        let track = |path: &str| {
            repo.upsert_track(
                &NewTrack {
                    path: path.into(),
                    title: Some("Song".into()),
                    ..Default::default()
                },
                None,
                &[],
            )
            .unwrap()
        };
        let own = track("/m/own.flac");
        let bare = track("/m/bare.flac");
        let missing = track("/m/missing.flac");
        repo.upsert_lyrics(own, "[00:01.00]from file", lyrics_source::LRC, false)
            .unwrap();
        repo.upsert_lyrics(own, "[00:01.00]from web", lyrics_source::WEB, false)
            .unwrap();
        repo.upsert_lyrics(missing, "", lyrics_source::WEB, true)
            .unwrap();

        let repo: Arc<dyn LibraryRepository> = Arc::new(repo);
        let gate: Arc<FetchGate> = Arc::default();
        let access = LibraryAccess {
            repo: repo.clone(),
            prefs: Arc::new(AccessPrefs::new(ArtistGrouping::AlbumArtist)),
            fetch_gate: gate.clone(),
            media: None,
        };
        let searches = LyricsAccess::new(repo, gate, |_| {});
        let prefs = |online: bool, prefer_web: bool| {
            access.prefs.set_lyrics(online, prefer_web);
        };
        let read = |id: i64| {
            let found = access.lyrics(id);
            (found.text, found.searchable)
        };

        prefs(true, false);
        assert_eq!(read(own), (Some("[00:01.00]from file".into()), false));
        assert_eq!(read(bare), (None, true));
        assert_eq!(read(missing), (None, false));

        prefs(true, true);
        assert_eq!(read(own), (Some("[00:01.00]from web".into()), false));

        prefs(false, false);
        assert_eq!(read(own), (Some("[00:01.00]from file".into()), false));
        assert_eq!(read(bare), (None, false));
        assert_eq!(read(missing), (None, false));

        let search = searches.begin_search(bare);
        assert!(access.lyrics(bare).searching);
        assert!(!access.lyrics(own).searching);
        drop(search);
        assert!(!access.lyrics(bare).searching);

        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_remote_reader_sorts_albums_like_the_albums_tab() {
        use pawse_remote::{AlbumSort, LibraryReader};

        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let folder = std::env::temp_dir().join(format!(
            "pawse-remote-albums-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&folder).unwrap();
        let repo = SqliteLibrary::open_at(folder.join("library.db")).unwrap();

        let older = repo.upsert_album("The Zebra", Some(1999), None).unwrap();
        let newer = repo.upsert_album("Apple", Some(2010), None).unwrap();
        for (album, album_title, title, path) in [
            (older, "The Zebra", "Stripes", "/m/z.flac"),
            (newer, "Apple", "Core", "/m/a.flac"),
        ] {
            repo.upsert_track(
                &NewTrack {
                    path: path.into(),
                    title: Some(title.into()),
                    album_title: Some(album_title.into()),
                    track_number: Some(1),
                    disc_number: Some(1),
                    ..Default::default()
                },
                Some(album),
                &[],
            )
            .unwrap();
        }

        let access = LibraryAccess {
            repo: Arc::new(repo),
            prefs: Arc::new(AccessPrefs::new(ArtistGrouping::AlbumArtist)),
            fetch_gate: Arc::default(),
            media: None,
        };
        let titles = |sort: AlbumSort, desc: bool| -> Vec<String> {
            access
                .albums(sort, desc)
                .into_iter()
                .map(|a| a.title)
                .collect()
        };

        assert_eq!(titles(AlbumSort::Title, false), ["Apple", "The Zebra"]);
        assert_eq!(titles(AlbumSort::Title, true), ["The Zebra", "Apple"]);
        assert_eq!(titles(AlbumSort::Year, false), ["The Zebra", "Apple"]);
        assert_eq!(titles(AlbumSort::Year, true), ["Apple", "The Zebra"]);

        let detail = access.album_detail(older).unwrap();
        assert_eq!(detail.title, "The Zebra");
        assert_eq!(detail.year, Some(1999));
        let tracks: Vec<&str> = detail.tracks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(tracks, ["Stripes"]);
        assert!(access.album_detail(older.max(newer) + 1).is_none());

        let _ = std::fs::remove_dir_all(&folder);
    }
}
