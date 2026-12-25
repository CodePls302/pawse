//! Artist photos and facts, looked up one artist at a time.

use artist_info::{ArtistFacts, Error, Lookup, Query};
use music_library::{ArtistInfoRow, LibraryRepository};

pub enum Step {
    Lookup(i64, String),
    Photo(i64, String, ArtistInfoRow),
}

pub enum Indexed {
    Saved(String),
    Skipped,
    Offline,
    Scanning,
}

pub fn pending(repo: &dyn LibraryRepository) -> Vec<Step> {
    let lookups = repo
        .artists_without_info()
        .unwrap_or_default()
        .into_iter()
        .map(|(artist_id, name)| Step::Lookup(artist_id, name));
    let photos = repo
        .artists_pending_photo()
        .unwrap_or_default()
        .into_iter()
        .map(|(artist_id, name, row)| Step::Photo(artist_id, name, row));
    lookups.chain(photos).collect()
}

/// Blocking. `scanning` is asked before anything is stored, since a scan renumbers artists.
pub fn run(
    lookup: &Lookup,
    repo: &dyn LibraryRepository,
    scanning: &dyn Fn() -> bool,
    step: Step,
) -> Indexed {
    match step {
        Step::Lookup(artist_id, name) => index_one(lookup, repo, scanning, artist_id, name),
        Step::Photo(artist_id, name, row) => {
            retry_photo(lookup, repo, scanning, artist_id, name, row)
        }
    }
}

fn index_one(
    lookup: &Lookup,
    repo: &dyn LibraryRepository,
    scanning: &dyn Fn() -> bool,
    artist_id: i64,
    name: String,
) -> Indexed {
    let titles = repo.artist_titles(artist_id).unwrap_or_default();
    if scanning() {
        return Indexed::Scanning;
    }
    if titles.albums.is_empty() && titles.tracks.is_empty() {
        return Indexed::Skipped;
    }
    let query = Query {
        name: &name,
        albums: &titles.albums,
        tracks: &titles.tracks,
    };
    let row = match lookup.find(&query) {
        Ok(Some(found)) => ArtistInfoRow {
            facts: serde_json::to_string(&found.facts).ok(),
            photo: found.photo,
            photo_pending: found.photo_pending,
            fetched_at: titles.read_at,
        },
        Ok(None) => ArtistInfoRow {
            fetched_at: titles.read_at,
            ..ArtistInfoRow::default()
        },
        Err(Error::Transport(e)) => {
            log::warn!("artist info: offline, stopping at {name}: {e}");
            return Indexed::Offline;
        }
        Err(e) => {
            log::warn!("artist info: lookup failed for {name}: {e}");
            return Indexed::Skipped;
        }
    };
    save(repo, &name, &row);
    Indexed::Saved(name)
}

fn retry_photo(
    lookup: &Lookup,
    repo: &dyn LibraryRepository,
    scanning: &dyn Fn() -> bool,
    artist_id: i64,
    name: String,
    mut row: ArtistInfoRow,
) -> Indexed {
    let facts = row
        .facts
        .as_deref()
        .and_then(|json| serde_json::from_str::<ArtistFacts>(json).ok());
    if let Some(mut facts) = facts {
        let titles = repo.artist_titles(artist_id).unwrap_or_default();
        if scanning() {
            return Indexed::Scanning;
        }
        if titles.albums.is_empty() && titles.tracks.is_empty() {
            return Indexed::Skipped;
        }
        let query = Query {
            name: &name,
            albums: &titles.albums,
            tracks: &titles.tracks,
        };
        match lookup.photo(&query, &mut facts) {
            Ok(photo) => {
                row.photo = photo;
                row.facts = serde_json::to_string(&facts).ok();
            }
            Err(Error::Status(code)) if is_permanent(code) => {
                log::info!("artist info: giving up on the photo of {name}: HTTP {code}");
            }
            Err(Error::Transport(e)) => {
                log::warn!("artist info: offline, photo retry stopped at {name}: {e}");
                return Indexed::Offline;
            }
            Err(e) => {
                log::warn!("artist info: photo retry failed for {name}: {e}");
                return Indexed::Skipped;
            }
        }
    }
    row.photo_pending = false;
    save(repo, &name, &row);
    Indexed::Saved(name)
}

fn is_permanent(status: u16) -> bool {
    (400..500).contains(&status) && status != 429
}

fn save(repo: &dyn LibraryRepository, name: &str, row: &ArtistInfoRow) {
    if let Err(e) = repo.save_artist_info(name, row) {
        log::error!("artist info: failed to store {name}: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_errors_except_throttling_are_permanent() {
        assert!(is_permanent(404));
        assert!(is_permanent(410));
        assert!(!is_permanent(429));
        assert!(!is_permanent(503));
    }
}
