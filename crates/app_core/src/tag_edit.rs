//! Editing tags: the file first, then the same rows a full rescan would produce.

use std::path::{Path, PathBuf};

use music_indexer::ingest::{clean_artist_names, disc_number, settle_derived_rows};
use music_library::{LibraryRepository, NewTrack};
use tag_writer::{CoverEdit, TrackTagEdits};

/// Writes the edits into a file. `tag_writer::write_metadata` wherever the app may write
/// next to the file; Android gives it a detour.
pub type Write<'a> = &'a dyn Fn(&Path, &TrackTagEdits) -> anyhow::Result<()>;

/// The album-level fields of a tag edit, applied to every track of one album.
/// Kept separate from [`tag_writer::TrackTagEdits`] because these describe a
/// shared `albums` row: writing them into a single file would leave the album's
/// other files disagreeing, and the next full rescan would undo the edit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AlbumTagEdits {
    pub album: Option<String>,
    pub album_artists: Vec<String>,
    pub year: Option<Option<i32>>,
    pub release_year: Option<Option<i32>>,
    pub genres: Vec<String>,
    /// Applied to every file of the album, since the cover is what the album screens
    /// show and one file disagreeing would surface as art that changes on rescan.
    pub cover: CoverEdit,
}

/// Re-read one file and patch its rows in place. Going back through
/// `read_metadata` rather than mapping the edits straight into SQL is what keeps
/// the row identical to what a full rescan would produce — normalization
/// (genre splitting, year extraction, title fallback) stays in one place.
pub fn reindex_one(repo: &dyn LibraryRepository, track_id: i64, path: &Path) -> anyhow::Result<()> {
    let scanned = music_indexer::metadata::read_metadata(path)?;

    let artist_names = clean_artist_names(scanned.artist_names.clone());
    let album_artist_names = clean_artist_names(scanned.album_artist_names.clone());
    let artist_ids = resolve_artists(repo, &artist_names)?;
    let album_title = music_library::clean_album_title(scanned.album_title.clone());

    let album_id = match album_title.as_deref() {
        Some(title) => Some(repo.upsert_album(title, scanned.year, None)?),
        None => None,
    };

    let new_track = NewTrack {
        path: scanned.path.to_string_lossy().into_owned(),
        title: scanned.title.clone(),
        album_title,
        artist_names,
        track_number: scanned.track_number,
        disc_number: disc_number(scanned.disc_number, &scanned.path),
        year: scanned.year,
        release_id: scanned.release_id.clone(),
        release_year: scanned.release_year,
        duration_ms: scanned.duration_ms,
        cover_art_id: None,
        start_offset_ms: scanned.start_offset_ms,
        bitrate: scanned.bitrate,
    };

    let upserted = repo.upsert_track(&new_track, album_id, &artist_ids)?;
    let album_artist_ids = resolve_artists(repo, &album_artist_names)?;
    repo.set_track_album_artists(upserted, &album_artist_ids)?;
    if upserted != track_id {
        log::error!(
            "Tag write moved track {} to a different row ({}); content key changed unexpectedly",
            track_id,
            upserted
        );
    }
    repo.set_track_genres(upserted, &scanned.genres)?;
    repo.set_track_cover(upserted, resolve_cover(repo, &scanned)?)?;
    Ok(())
}

/// Store the cover the file now resolves to and hand back its id, or `None` when the
/// file has none. Reads whatever `read_metadata` decided, so an embedded picture and a
/// neighbouring image file are treated exactly as a scan would treat them.
fn resolve_cover(
    repo: &dyn LibraryRepository,
    scanned: &music_indexer::ScannedTrack,
) -> anyhow::Result<Option<i64>> {
    let Some(music_indexer::CoverArt::Bytes {
        data,
        source_path,
        embedded,
    }) = &scanned.cover_art
    else {
        return Ok(None);
    };
    Ok(Some(repo.save_cover_art(
        data,
        &source_path.to_string_lossy(),
        *embedded,
    )?))
}

/// How a track tag edit gave out. Each needs its own recovery: a refusal and a
/// failed write both leave the file and the DB untouched, while a failed re-index
/// means the file already moved on and only a full rescan can catch the DB up.
#[derive(Debug)]
pub enum TagEditFailure {
    Refused(&'static str),
    Write(anyhow::Error),
    Reindex(anyhow::Error),
}

/// Everything one track tag edit does to disk and to the DB, in order. Lifted out
/// of the spawned task so tests exercise this sequence rather than a re-creation
/// of it; the task keeps the error handling, which needs its own context.
pub fn apply_track_tags(
    repo: &dyn LibraryRepository,
    track_id: i64,
    path: &Path,
    edits: &TrackTagEdits,
    write: Write,
) -> std::result::Result<(), TagEditFailure> {
    match repo.track(track_id) {
        Ok(Some(track)) if track.is_cue => return Err(TagEditFailure::Refused("cue track")),
        Ok(Some(_)) => {}
        Ok(None) => return Err(TagEditFailure::Refused("unknown track")),
        Err(e) => return Err(TagEditFailure::Reindex(e.into())),
    }
    write(path, edits).map_err(TagEditFailure::Write)?;
    reindex_one(repo, track_id, path).map_err(TagEditFailure::Reindex)?;
    settle_derived_rows(repo, "tag edit");
    Ok(())
}

/// The same for a whole album: write the shared fields into every track, then settle
/// the `albums` row the new key landed on. Returns how many files
/// actually changed; the error carries the file it stopped on.
pub fn apply_album_tags(
    repo: &dyn LibraryRepository,
    tracks: &[music_library::Track],
    edits: &AlbumTagEdits,
    write: Write,
) -> std::result::Result<usize, (String, anyhow::Error)> {
    let mut written = 0usize;
    for track in tracks {
        let path = PathBuf::from(&track.path);
        match write_album_fields(repo, track.id, &path, edits, write) {
            Ok(true) => written += 1,
            Ok(false) => {}
            Err(e) => return Err((track.path.clone(), e)),
        }
    }
    settle_derived_rows(repo, "album tag edit");
    Ok(written)
}

/// Whether the file's cover is already what the edit asks for, so that re-saving an
/// album without touching its art does not rewrite every one of its files.
///
/// Compares the *embedded* picture only. An album whose art comes from a neighbouring
/// image file reads back as `embedded: false`, and asking to `Replace` it has to write
/// even when the bytes match, or the picture would never move into the tag where it
/// takes priority.
fn cover_already_matches(current: &music_indexer::ScannedTrack, edit: &CoverEdit) -> bool {
    let embedded = match &current.cover_art {
        Some(music_indexer::CoverArt::Bytes {
            data,
            embedded: true,
            ..
        }) => Some(data.as_slice()),
        _ => None,
    };
    match edit {
        CoverEdit::Keep => true,
        CoverEdit::Remove => embedded.is_none(),
        CoverEdit::Replace { bytes } => embedded == Some(bytes.as_slice()),
    }
}

/// Overwrite only the album-level fields of one file, keeping its per-track tags
/// as they are on disk.
pub fn write_album_fields(
    repo: &dyn LibraryRepository,
    track_id: i64,
    path: &Path,
    edits: &AlbumTagEdits,
    write: Write,
) -> anyhow::Result<bool> {
    let current = music_indexer::metadata::read_metadata(path)?;
    if current.album_title == edits.album
        && edits.year.is_none_or(|year| current.year == year)
        && edits
            .release_year
            .is_none_or(|year| current.release_year == year)
        && current.album_artist_names == edits.album_artists
        && current.genres == edits.genres
        && cover_already_matches(&current, &edits.cover)
    {
        return Ok(false);
    }
    let merged = TrackTagEdits {
        title: current.title,
        artists: current.artist_names,
        album: edits.album.clone(),
        album_artists: edits.album_artists.clone(),
        track_number: current.track_number,
        disc_number: current.disc_number,
        year: edits.year.unwrap_or(current.year),
        release_year: edits.release_year,
        genres: edits.genres.clone(),
        removed_tags: Vec::new(),
        added_tags: Vec::new(),
        cover: edits.cover.clone(),
    };
    write(path, &merged)?;
    reindex_one(repo, track_id, path)?;
    Ok(true)
}

fn resolve_artists(
    repo: &dyn LibraryRepository,
    names: &[String],
) -> anyhow::Result<Vec<(i64, i32)>> {
    let mut ids = Vec::with_capacity(names.len());
    for (position, name) in names.iter().enumerate() {
        ids.push((repo.upsert_artist(name)?, position as i32));
    }
    Ok(ids)
}
