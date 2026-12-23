//! Turning indexer output into library rows: the clean-up every scanned track gets
//! before it is stored, and the derived rows a finished scan settles. Shared by the
//! desktop app and the Android build so both catalogue the same files identically.

use std::path::Path;

use music_library::{LibraryRepository, ScanLyrics, ScanTrack};

use crate::types::PreparedTrack;

pub fn is_placeholder_artist(name: &str) -> bool {
    matches!(
        name.to_lowercase().as_str(),
        "" | "[no artist]"
            | "no artist"
            | "[unknown]"
            | "<unknown>"
            | "unknown"
            | "unknown artist"
            | "[unknown artist]"
            | "n/a"
            | "none"
    )
}

pub fn clean_artist_names(names: Vec<String>) -> Vec<String> {
    names
        .into_iter()
        .map(|name| name.trim().to_string())
        .filter(|name| !is_placeholder_artist(name))
        .collect()
}

pub fn disc_number(tagged: Option<u32>, path: &Path) -> Option<u32> {
    tagged.or_else(|| crate::cue::folder_disc_number(path))
}

pub fn to_scan_track(track: PreparedTrack) -> ScanTrack {
    let file_size = std::fs::metadata(&track.path).ok().map(|meta| meta.len());
    ScanTrack {
        file_size,
        path: track.path.to_string_lossy().into_owned(),
        title: track.title,
        album_title: music_library::clean_album_title(track.album_title),
        artist_names: clean_artist_names(track.artist_names),
        album_artist_names: clean_artist_names(track.album_artist_names),
        track_number: track.track_number,
        disc_number: disc_number(track.disc_number, &track.path),
        year: track.year,
        release_id: track.release_id,
        release_year: track.release_year,
        genres: track.genres,
        duration_ms: track.duration_ms,
        cover_hash: track.cover_hash,
        start_offset_ms: track.start_offset_ms,
        bitrate: track.bitrate,
        is_cue: track.is_cue,
        lyrics: track
            .lyrics
            .into_iter()
            .map(|l| ScanLyrics {
                text: l.text,
                source: l.source.as_str().to_string(),
            })
            .collect(),
    }
}

pub fn settle_derived_rows(repo: &dyn LibraryRepository, what: &str) {
    if let Err(e) = repo.regroup_albums() {
        log::error!("Failed to regroup albums after {}: {}", what, e);
    }
    if let Err(e) = repo.resolve_album_covers() {
        log::error!("Failed to resolve album covers after {}: {}", what, e);
    }
    if let Err(e) = repo.resolve_album_years() {
        log::error!("Failed to resolve album years after {}: {}", what, e);
    }
    if let Err(e) = repo.resolve_album_artists() {
        log::error!("Failed to resolve album artists after {}: {}", what, e);
    }
    if let Err(e) = repo.refresh_item_snapshots() {
        log::error!("Failed to refresh item snapshots after {}: {}", what, e);
    }
    if let Err(e) = repo.delete_orphaned_albums_and_artists() {
        log::error!("Failed to clean up after {}: {}", what, e);
    }
}
