//! The genres that were heard, for showing them next to the tagged ones.

use std::collections::HashMap;
use std::sync::LazyLock;

use audio_embedding::EMBEDDING_VERSION;
use music_library::{LibraryRepository, SoundGenres};

const TRACK_MIN: f32 = 0.2;
const ALBUM_MIN: f32 = 0.12;
const PER_ALBUM: usize = 3;
const MIN_TRACKS: i64 = 5;

static NAMES: LazyLock<Vec<(u16, &'static str)>> =
    LazyLock::new(|| audio_embedding::styles::genre_names().collect());

fn name(genre: u16) -> Option<&'static str> {
    NAMES
        .binary_search_by_key(&genre, |(id, _)| *id)
        .ok()
        .map(|ix| NAMES[ix].1)
}

pub fn filter() -> SoundGenres<'static> {
    SoundGenres {
        names: NAMES.as_slice(),
        min_score: TRACK_MIN,
        min_tracks: MIN_TRACKS,
    }
}

pub fn albums(
    repo: &dyn LibraryRepository,
    tags: &HashMap<i64, Vec<String>>,
    album_id: Option<i64>,
) -> HashMap<i64, Vec<String>> {
    let ids = repo
        .album_sound_genres(EMBEDDING_VERSION, ALBUM_MIN, 2 * PER_ALBUM, album_id)
        .unwrap_or_else(|e| {
            log::warn!("sound genres of albums: {e}");
            HashMap::new()
        });
    let mut map = HashMap::with_capacity(ids.len());
    for (album, genres) in ids {
        let tagged: Vec<String> = tags
            .get(&album)
            .into_iter()
            .flatten()
            .map(|t| t.to_lowercase())
            .collect();
        let names: Vec<String> = genres
            .into_iter()
            .filter_map(name)
            .filter(|name| !tagged.contains(&name.to_lowercase()))
            .take(PER_ALBUM)
            .map(str::to_string)
            .collect();
        if !names.is_empty() {
            map.insert(album, names);
        }
    }
    map
}
