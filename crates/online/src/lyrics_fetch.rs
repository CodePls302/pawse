use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use music_library::LibraryRepository;

pub fn variants(repo: &dyn LibraryRepository, track_id: i64) -> Vec<music_library::StoredLyrics> {
    repo.lyrics_variants(track_id).unwrap_or_else(|e| {
        log::error!("Failed to read lyrics for track {track_id}: {e}");
        Vec::new()
    })
}

/// A cloneable handle, so a view can read and write lyrics on a background thread.
#[derive(Clone)]
pub struct LyricsAccess {
    repo: Arc<dyn LibraryRepository>,
    changed: Arc<dyn Fn(i64) + Send + Sync>,
    fetch_gate: Arc<FetchGate>,
}

#[derive(Default)]
pub struct FetchGate {
    epoch: AtomicU64,
    writes: Mutex<()>,
    searching: Mutex<HashSet<i64>>,
}

pub struct SearchGuard {
    gate: Arc<FetchGate>,
    track_id: i64,
}

impl FetchGate {
    pub fn searching(&self, track_id: i64) -> bool {
        self.searching.lock().unwrap().contains(&track_id)
    }
}

impl Drop for SearchGuard {
    fn drop(&mut self) {
        self.gate.searching.lock().unwrap().remove(&self.track_id);
    }
}

impl LyricsAccess {
    pub fn new(
        repo: Arc<dyn LibraryRepository>,
        fetch_gate: Arc<FetchGate>,
        changed: impl Fn(i64) + Send + Sync + 'static,
    ) -> Self {
        Self {
            repo,
            changed: Arc::new(changed),
            fetch_gate,
        }
    }

    pub fn variants(&self, track_id: i64) -> Vec<music_library::StoredLyrics> {
        variants(&*self.repo, track_id)
    }

    pub fn first_artist(&self, track_id: i64) -> Option<String> {
        self.repo
            .track_artists(track_id)
            .unwrap_or_default()
            .into_iter()
            .next()
    }

    pub fn album_title(&self, album_id: i64) -> Option<String> {
        self.repo.album_title(album_id).ok().flatten()
    }

    pub fn fetch_epoch(&self) -> u64 {
        self.fetch_gate.epoch.load(Ordering::SeqCst)
    }

    pub fn is_searching(&self, track_id: i64) -> bool {
        self.fetch_gate.searching(track_id)
    }

    pub fn begin_search(&self, track_id: i64) -> Option<SearchGuard> {
        self.fetch_gate
            .searching
            .lock()
            .unwrap()
            .insert(track_id)
            .then(|| SearchGuard {
                gate: self.fetch_gate.clone(),
                track_id,
            })
    }

    pub fn look_up(
        &self,
        track_id: i64,
        title: String,
        album_id: Option<i64>,
        duration_secs: Option<u64>,
        epoch: u64,
    ) -> bool {
        let query = lyrics::LyricsQuery {
            artist: self.first_artist(track_id).unwrap_or_default(),
            title,
            album: album_id.and_then(|id| self.album_title(id)),
            duration_secs,
        };
        match lyrics::fetch(&query) {
            Ok(Some(found)) => {
                log::info!("lyrics for track {track_id} from {}", found.provider);
                self.save_fetched(track_id, &found.text, epoch)
            }
            Ok(None) => self.mark_not_found(track_id, epoch),
            Err(e) => {
                log::warn!("lyrics fetch failed for track {}: {}", track_id, e);
                false
            }
        }
    }

    /// Fetches already running write nothing after this.
    pub fn void_fetches(&self) {
        self.fetch_gate.epoch.fetch_add(1, Ordering::SeqCst);
    }

    pub fn delete_fetched(&self) {
        let _writes = self.fetch_gate.writes.lock().unwrap();
        match self
            .repo
            .delete_lyrics_source(music_library::lyrics_source::WEB)
        {
            Ok(0) => {}
            Ok(n) => log::info!("Forgot {n} web lyrics rows"),
            Err(e) => log::error!("Failed to forget web lyrics: {e}"),
        }
    }

    /// Returns whether the row was written and `changed` called, so the
    /// caller knows a reload will render (vs. a write failure it must handle).
    pub fn save_fetched(&self, track_id: i64, text: &str, epoch: u64) -> bool {
        let _writes = self.fetch_gate.writes.lock().unwrap();
        if self.fetch_epoch() != epoch {
            return false;
        }
        if let Err(e) =
            self.repo
                .upsert_lyrics(track_id, text, music_library::lyrics_source::WEB, false)
        {
            log::error!("Failed to save lyrics for track {}: {}", track_id, e);
            return false;
        }
        (self.changed)(track_id);
        true
    }

    pub fn mark_not_found(&self, track_id: i64, epoch: u64) -> bool {
        let _writes = self.fetch_gate.writes.lock().unwrap();
        if self.fetch_epoch() != epoch {
            return false;
        }
        if self
            .variants(track_id)
            .iter()
            .any(|v| v.source == music_library::lyrics_source::WEB && !v.not_found)
        {
            return true;
        }
        if let Err(e) =
            self.repo
                .upsert_lyrics(track_id, "", music_library::lyrics_source::WEB, true)
        {
            log::error!(
                "Failed to mark lyrics not-found for track {}: {}",
                track_id,
                e
            );
            return false;
        }
        (self.changed)(track_id);
        true
    }
}

#[cfg(test)]
mod tests {
    use music_library::{NewTrack, SqliteLibrary};

    use super::*;

    #[test]
    fn forgetting_fetched_lyrics_voids_the_fetches_already_running() {
        let dir = tempfile::tempdir().unwrap();
        let repo: Arc<dyn LibraryRepository> =
            Arc::new(SqliteLibrary::open_at(dir.path().join("lyrics.db")).unwrap());
        let track = |path: &str| {
            repo.upsert_track(
                &NewTrack {
                    path: path.into(),
                    title: Some(path.into()),
                    ..Default::default()
                },
                None,
                &[],
            )
            .unwrap()
        };
        let (a, b) = (track("/m/a.flac"), track("/m/b.flac"));
        let access = LyricsAccess::new(repo.clone(), Arc::default(), |_| {});
        let fetched = |id: i64| {
            repo.lyrics_variants(id)
                .unwrap()
                .into_iter()
                .filter(|v| v.source == music_library::lyrics_source::WEB)
                .count()
        };

        let before = access.fetch_epoch();
        assert!(access.save_fetched(a, "la la", before));
        assert!(access.mark_not_found(b, before));
        access.void_fetches();
        access.delete_fetched();
        assert_eq!((fetched(a), fetched(b)), (0, 0));

        assert!(!access.save_fetched(a, "la la", before));
        assert!(!access.mark_not_found(b, before));
        assert_eq!((fetched(a), fetched(b)), (0, 0));

        assert!(access.save_fetched(a, "la la", access.fetch_epoch()));
        assert_eq!(fetched(a), 1);
        assert!(access.mark_not_found(a, access.fetch_epoch()));
        assert!(
            repo.lyrics_variants(a)
                .unwrap()
                .iter()
                .any(|v| v.source == music_library::lyrics_source::WEB && v.text == "la la"),
            "a search that found nothing never replaces one that found"
        );
    }
}
