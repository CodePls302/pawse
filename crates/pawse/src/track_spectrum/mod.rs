//! Highlighted-track spectral graph preview: hover/keyboard highlight tracking,
//! debounced background spectral analysis, in-memory LRU + SQLite caching, and
//! the non-layout-shifting dock overlay rendered in [`crate::main_view::MainView`].

pub mod dock;

use std::collections::{HashMap, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::{App, AppContext, Context, Entity, EntityId, SharedString, Subscription, Task};
use music_library::remote::{self, Location};
use music_library::{LibraryRepository, StoredSpectrogram, Track};
use spectrum::TrackSpectrogram;

use crate::library_service::LibraryEvent;
use crate::remote_media::RemoteMedia;
use crate::services::Services;
use crate::settings_store::SettingsStore;
use track_analysis::spectrogram::{AnalyzeError, FileFingerprint, SPECTROGRAM_VERSION};

pub const DEBOUNCE_DELAY: Duration = Duration::from_millis(95);
const HIDE_GRACE_DELAY: Duration = Duration::from_millis(160);
const LRU_CAPACITY: usize = 256;

/// Metadata for the currently highlighted track shown in the spectral preview dock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HighlightedTrack {
    pub id: i64,
    pub title: SharedString,
    pub artist: SharedString,
    pub duration_ms: Option<i64>,
    pub path: String,
    pub start_offset_ms: i32,
}

impl HighlightedTrack {
    pub fn from_track(track: &Track, artist: SharedString) -> Self {
        Self {
            id: track.id,
            title: track.title.clone().into(),
            artist,
            duration_ms: track.duration_ms,
            path: track.path.clone(),
            start_offset_ms: track.start_offset_ms,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HighlightSource {
    Pointer { list_id: EntityId, track_id: i64 },
    Keyboard { list_id: EntityId, track_id: i64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnavailableReason {
    RemoteUncached,
    MissingFile,
    DecodeFailed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreviewStatus {
    Loading,
    Ready {
        spectrogram: Arc<TrackSpectrogram>,
        from_cache: bool,
    },
    Unavailable(UnavailableReason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HighlightDecision {
    NoWork,
    CachedHit,
    ScheduleAnalysis { generation: u64 },
}

#[derive(Clone)]
struct LruEntry {
    path: String,
    start_offset_ms: i32,
    spectrogram: Arc<TrackSpectrogram>,
}

/// Bounded in-memory LRU cache keyed by `track_id`, validated against path and
/// CUE `start_offset_ms` so revisiting tracks while scrolling is instantaneous.
pub struct SpectrogramLru {
    capacity: usize,
    entries: HashMap<i64, LruEntry>,
    order: VecDeque<i64>,
}

impl SpectrogramLru {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            entries: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    pub fn get(
        &mut self,
        track_id: i64,
        path: &str,
        start_offset_ms: i32,
    ) -> Option<Arc<TrackSpectrogram>> {
        let entry = self.entries.get(&track_id)?;
        if entry.path != path || entry.start_offset_ms != start_offset_ms {
            self.entries.remove(&track_id);
            self.remove_order(track_id);
            return None;
        }
        let spec = entry.spectrogram.clone();
        self.touch(track_id);
        Some(spec)
    }

    pub fn insert(
        &mut self,
        track_id: i64,
        path: String,
        start_offset_ms: i32,
        spectrogram: Arc<TrackSpectrogram>,
    ) {
        if let std::collections::hash_map::Entry::Occupied(mut entry) = self.entries.entry(track_id)
        {
            entry.insert(LruEntry {
                path,
                start_offset_ms,
                spectrogram,
            });
            self.touch(track_id);
            return;
        }
        while self.entries.len() >= self.capacity {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            } else {
                break;
            }
        }
        self.entries.insert(
            track_id,
            LruEntry {
                path,
                start_offset_ms,
                spectrogram,
            },
        );
        self.order.push_back(track_id);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn touch(&mut self, track_id: i64) {
        self.remove_order(track_id);
        self.order.push_back(track_id);
    }

    fn remove_order(&mut self, track_id: i64) {
        if let Some(pos) = self.order.iter().position(|&id| id == track_id) {
            self.order.remove(pos);
        }
    }
}

/// Pure highlight & request-superseding state machine (no GPUI dependency so
/// debounce/superseding transitions can be unit tested directly).
pub struct HighlightController {
    current: Option<HighlightedTrack>,
    source: Option<HighlightSource>,
    status: PreviewStatus,
    generation: u64,
}

impl Default for HighlightController {
    fn default() -> Self {
        Self::new()
    }
}

impl HighlightController {
    pub fn new() -> Self {
        Self {
            current: None,
            source: None,
            status: PreviewStatus::Loading,
            generation: 0,
        }
    }

    pub fn current(&self) -> Option<&HighlightedTrack> {
        self.current.as_ref()
    }

    pub fn source(&self) -> Option<HighlightSource> {
        self.source
    }

    pub fn status(&self) -> &PreviewStatus {
        &self.status
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn highlight(
        &mut self,
        track: HighlightedTrack,
        source: HighlightSource,
        cached: Option<Arc<TrackSpectrogram>>,
    ) -> HighlightDecision {
        let same_track = self.current.as_ref().is_some_and(|cur| {
            cur.id == track.id
                && cur.path == track.path
                && cur.start_offset_ms == track.start_offset_ms
        });
        if same_track {
            self.source = Some(source);
            if let Some(cur) = self.current.as_mut() {
                cur.title = track.title;
                cur.artist = track.artist;
                cur.duration_ms = track.duration_ms;
            }
            if matches!(self.status, PreviewStatus::Ready { .. }) {
                return HighlightDecision::NoWork;
            }
            if let Some(spec) = cached {
                self.status = PreviewStatus::Ready {
                    spectrogram: spec,
                    from_cache: true,
                };
                return HighlightDecision::CachedHit;
            }
            return HighlightDecision::NoWork;
        }

        self.generation = self.generation.wrapping_add(1);
        self.current = Some(track);
        self.source = Some(source);

        if let Some(spec) = cached {
            self.status = PreviewStatus::Ready {
                spectrogram: spec,
                from_cache: true,
            };
            HighlightDecision::CachedHit
        } else {
            self.status = PreviewStatus::Loading;
            HighlightDecision::ScheduleAnalysis {
                generation: self.generation,
            }
        }
    }

    /// Returns true if `pointer_leave` matches the currently active pointer highlight.
    pub(crate) fn matches_pointer(&self, list_id: EntityId, track_id: i64) -> bool {
        self.source == Some(HighlightSource::Pointer { list_id, track_id })
    }

    /// Applies an async analysis result only if its generation is still current.
    pub(crate) fn apply_result(&mut self, generation: u64, status: PreviewStatus) -> bool {
        if generation != self.generation || self.current.is_none() {
            return false;
        }
        self.status = status;
        true
    }

    pub(crate) fn clear(&mut self) -> bool {
        let had = self.current.take().is_some();
        self.source = None;
        self.status = PreviewStatus::Loading;
        self.generation = self.generation.wrapping_add(1);
        had
    }
}

/// Shared GPUI entity holding the currently highlighted track's spectral preview.
pub struct TrackSpectrumPreview {
    controller: HighlightController,
    lru: SpectrogramLru,
    repo: Arc<dyn LibraryRepository>,
    remote_media: RemoteMedia,
    active_cancel: Option<Arc<AtomicBool>>,
    pending_task: Option<Task<()>>,
    hide_task: Option<Task<()>>,
    _library_sub: Subscription,
    _settings_sub: Subscription,
    _appearance_sub: Subscription,
}

impl TrackSpectrumPreview {
    pub fn create(
        repo: Arc<dyn LibraryRepository>,
        remote_media: RemoteMedia,
        library_event_bus: &Entity<crate::services::LibraryEventsBus>,
        cx: &mut App,
    ) -> Entity<Self> {
        let prune_repo = repo.clone();
        cx.background_executor()
            .spawn_with_priority(gpui::Priority::Low, async move {
                if let Err(e) = prune_repo.prune_track_spectrograms(SPECTROGRAM_VERSION) {
                    log::debug!("track_spectrum: pruning old rows failed: {e}");
                }
            })
            .detach();

        cx.new(|cx| {
            let library_sub = cx.subscribe(
                library_event_bus,
                |this: &mut Self, _, event: &LibraryEvent, cx| {
                    if matches!(
                        event,
                        LibraryEvent::CatalogChanged | LibraryEvent::TagsSaved
                    ) {
                        this.lru.clear();
                        cx.notify();
                    }
                },
            );
            let sync_enabled = |this: &mut Self, cx: &mut Context<Self>| {
                if !crate::playlist_appearance::effective_spectrum(cx).track_spectrum_preview {
                    this.clear_now(cx);
                } else {
                    cx.notify();
                }
            };
            let settings_sub = cx.observe_global::<SettingsStore>(sync_enabled);
            let appearance_sub = cx
                .observe_global::<crate::playlist_appearance::ActivePlaylistAppearance>(
                    sync_enabled,
                );
            Self {
                controller: HighlightController::new(),
                lru: SpectrogramLru::new(LRU_CAPACITY),
                repo,
                remote_media,
                active_cancel: None,
                pending_task: None,
                hide_task: None,
                _library_sub: library_sub,
                _settings_sub: settings_sub,
                _appearance_sub: appearance_sub,
            }
        })
    }

    pub fn current(&self) -> Option<&HighlightedTrack> {
        self.controller.current()
    }

    pub fn status(&self) -> &PreviewStatus {
        self.controller.status()
    }

    pub fn is_keyboard_highlighted(&self, list_id: EntityId, track_id: i64) -> bool {
        self.controller.source() == Some(HighlightSource::Keyboard { list_id, track_id })
    }

    pub fn has_keyboard_highlight(&self) -> bool {
        matches!(
            self.controller.source(),
            Some(HighlightSource::Keyboard { .. })
        )
    }

    /// Highlights `track` from pointer hover or keyboard navigation.
    pub fn highlight(
        &mut self,
        track: HighlightedTrack,
        source: HighlightSource,
        cx: &mut Context<Self>,
    ) {
        if !crate::playlist_appearance::effective_spectrum(cx).track_spectrum_preview {
            return;
        }
        self.hide_task = None;

        let cached = self.lru.get(track.id, &track.path, track.start_offset_ms);
        let decision = self.controller.highlight(track.clone(), source, cached);

        match decision {
            HighlightDecision::NoWork => {}
            HighlightDecision::CachedHit => {
                self.cancel_inflight();
                cx.notify();
            }
            HighlightDecision::ScheduleAnalysis { generation } => {
                self.cancel_inflight();
                let cancel = Arc::new(AtomicBool::new(false));
                self.active_cancel = Some(cancel.clone());
                let repo = self.repo.clone();
                let remote_media = self.remote_media.clone();

                self.pending_task = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(DEBOUNCE_DELAY).await;
                    if cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    let task_track = track.clone();
                    let task_cancel = cancel.clone();
                    let outcome = cx
                        .background_executor()
                        .spawn_with_priority(gpui::Priority::Low, async move {
                            load_or_analyze(&task_track, &repo, &remote_media, &task_cancel)
                        })
                        .await;
                    let Some(status) = outcome else {
                        return;
                    };
                    let _ = this.update(cx, |this, cx| {
                        this.finish_analysis(generation, &track, status, cx);
                    });
                }));
                cx.notify();
            }
        }
    }

    /// Called when the pointer leaves a track row. Uses a short grace period so
    /// moving smoothly between rows never flickers the dock.
    pub fn pointer_leave(&mut self, list_id: EntityId, track_id: i64, cx: &mut Context<Self>) {
        if !self.controller.matches_pointer(list_id, track_id) {
            return;
        }
        self.hide_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HIDE_GRACE_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                if this.controller.matches_pointer(list_id, track_id) {
                    this.clear_now(cx);
                }
            });
        }));
    }

    /// Immediately clears any active highlight and cancels pending analysis.
    pub fn clear_now(&mut self, cx: &mut Context<Self>) {
        self.hide_task = None;
        self.cancel_inflight();
        if self.controller.clear() {
            cx.notify();
        }
    }

    fn cancel_inflight(&mut self) {
        if let Some(cancel) = self.active_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.pending_task = None;
    }

    fn finish_analysis(
        &mut self,
        generation: u64,
        track: &HighlightedTrack,
        status: PreviewStatus,
        cx: &mut Context<Self>,
    ) {
        if let PreviewStatus::Ready {
            ref spectrogram, ..
        } = status
        {
            self.lru.insert(
                track.id,
                track.path.clone(),
                track.start_offset_ms,
                spectrogram.clone(),
            );
        }
        if self.controller.apply_result(generation, status) {
            self.active_cancel = None;
            self.pending_task = None;
            cx.notify();
        }
    }
}

/// Computes the next highlighted row index when stepping by `delta` (+1 / -1).
/// Starts from `fallback` (e.g. currently playing row) or the list edge when
/// nothing is highlighted yet.
pub fn step_highlight_index(
    current: Option<usize>,
    fallback: Option<usize>,
    len: usize,
    delta: isize,
) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let next = match current {
        Some(ix) => {
            if delta >= 0 {
                ix.saturating_add(delta as usize).min(len - 1)
            } else {
                ix.saturating_sub(delta.unsigned_abs())
            }
        }
        None => match fallback.filter(|&ix| ix < len) {
            Some(ix) => {
                if delta >= 0 {
                    ix.saturating_add(delta as usize).min(len - 1)
                } else {
                    ix.saturating_sub(delta.unsigned_abs())
                }
            }
            None => {
                if delta >= 0 {
                    0
                } else {
                    len - 1
                }
            }
        },
    };
    Some(next)
}

/// Convenience helper for track rows to feed pointer hover enter/leave cleanly
/// without notifying the host track-list entity (preserving `view_cache`).
pub fn on_row_hover(
    hovered: bool,
    list_id: EntityId,
    track: &Track,
    artist: SharedString,
    cx: &mut App,
) {
    let preview = cx.global::<Services>().track_spectrum.clone();
    if hovered {
        let highlighted = HighlightedTrack::from_track(track, artist);
        preview.update(cx, |preview, cx| {
            preview.highlight(
                highlighted,
                HighlightSource::Pointer {
                    list_id,
                    track_id: track.id,
                },
                cx,
            );
        });
    } else {
        let track_id = track.id;
        preview.update(cx, |preview, cx| {
            preview.pointer_leave(list_id, track_id, cx);
        });
    }
}

/// Convenience helper for keyboard-stepped highlight in track lists.
pub fn set_keyboard_highlight(
    list_id: EntityId,
    track: &Track,
    artist: SharedString,
    cx: &mut App,
) {
    let preview = cx.global::<Services>().track_spectrum.clone();
    let highlighted = HighlightedTrack::from_track(track, artist);
    preview.update(cx, |preview, cx| {
        preview.highlight(
            highlighted,
            HighlightSource::Keyboard {
                list_id,
                track_id: track.id,
            },
            cx,
        );
    });
}

fn resolve_local_audio(
    locator: &str,
    remote_media: &RemoteMedia,
) -> Result<(PathBuf, FileFingerprint), UnavailableReason> {
    match remote::location(locator) {
        Location::File(file) => {
            let fp = FileFingerprint::of_path(file).ok_or(UnavailableReason::MissingFile)?;
            Ok((file.to_path_buf(), fp))
        }
        Location::Remote(reference) => {
            let cached = remote_media
                .peek_cached(&reference)
                .ok_or(UnavailableReason::RemoteUncached)?;
            let fp = FileFingerprint::of_path(&cached).ok_or(UnavailableReason::RemoteUncached)?;
            Ok((cached, fp))
        }
        Location::Invalid => Err(UnavailableReason::MissingFile),
    }
}

fn load_or_analyze(
    track: &HighlightedTrack,
    repo: &Arc<dyn LibraryRepository>,
    remote_media: &RemoteMedia,
    cancel: &AtomicBool,
) -> Option<PreviewStatus> {
    if cancel.load(Ordering::Relaxed) {
        return None;
    }

    let (file_path, fp) = match resolve_local_audio(&track.path, remote_media) {
        Ok(found) => found,
        Err(reason) => return Some(PreviewStatus::Unavailable(reason)),
    };

    if let Ok(Some(stored)) =
        repo.track_spectrogram(track.id, SPECTROGRAM_VERSION, fp.mtime_secs, fp.size)
    {
        let spec = TrackSpectrogram {
            slices: stored.slices,
            bands: stored.bands,
            duration_ms: stored.duration_ms,
            sample_rate: stored.sample_rate,
            cells: stored.data,
        };
        if spec.is_valid() {
            return Some(PreviewStatus::Ready {
                spectrogram: Arc::new(spec),
                from_cache: true,
            });
        }
    }

    if cancel.load(Ordering::Relaxed) {
        return None;
    }

    let analyzed = catch_unwind(AssertUnwindSafe(|| {
        track_analysis::spectrogram::analyze_file(
            &file_path,
            track.start_offset_ms,
            track.duration_ms,
            cancel,
        )
    }));

    match analyzed {
        Ok(Ok(spec)) => {
            let stored = StoredSpectrogram {
                item_id: track.id,
                file_mtime: fp.mtime_secs,
                file_size: fp.size,
                slices: spec.slices,
                bands: spec.bands,
                duration_ms: spec.duration_ms,
                sample_rate: spec.sample_rate,
                data: spec.cells.clone(),
            };
            if let Err(e) = repo.save_track_spectrogram(SPECTROGRAM_VERSION, &stored) {
                log::debug!(
                    "track_spectrum: saving spectrogram for {} failed: {e}",
                    track.id
                );
            }
            Some(PreviewStatus::Ready {
                spectrogram: Arc::new(spec),
                from_cache: false,
            })
        }
        Ok(Err(AnalyzeError::Cancelled)) => None,
        Ok(Err(AnalyzeError::DecodeFailed)) => {
            Some(PreviewStatus::Unavailable(UnavailableReason::DecodeFailed))
        }
        Err(_) => {
            log::warn!("track_spectrum: decoder panicked on track {}", track.id);
            Some(PreviewStatus::Unavailable(UnavailableReason::DecodeFailed))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_entity_id(n: u64) -> EntityId {
        EntityId::from(n)
    }

    fn make_track(id: i64, title: &str) -> HighlightedTrack {
        HighlightedTrack {
            id,
            title: title.to_string().into(),
            artist: "Artist".into(),
            duration_ms: Some(180_000),
            path: format!("/music/{id}.flac"),
            start_offset_ms: 0,
        }
    }

    fn dummy_spec(seed: u8) -> Arc<TrackSpectrogram> {
        Arc::new(TrackSpectrogram {
            slices: 4,
            bands: 4,
            duration_ms: 180_000,
            sample_rate: 44_100,
            cells: vec![seed; 16],
        })
    }

    #[test]
    fn lru_evicts_least_recently_used_and_invalidates_changed_path() {
        let mut lru = SpectrogramLru::new(2);
        lru.insert(1, "/a.flac".into(), 0, dummy_spec(1));
        lru.insert(2, "/b.flac".into(), 0, dummy_spec(2));
        // Touch 1 so 2 becomes LRU.
        assert_eq!(lru.get(1, "/a.flac", 0).unwrap().cells[0], 1);
        lru.insert(3, "/c.flac".into(), 0, dummy_spec(3));

        assert_eq!(lru.len(), 2);
        assert!(lru.get(2, "/b.flac", 0).is_none());
        assert!(lru.get(1, "/a.flac", 0).is_some());
        assert!(lru.get(3, "/c.flac", 0).is_some());

        // Path or CUE offset mismatch invalidates entry cleanly.
        assert!(lru.get(1, "/a-renamed.flac", 0).is_none());
        assert_eq!(lru.len(), 1);
        assert!(lru.get(3, "/c.flac", 5_000).is_none());
        assert!(lru.is_empty());
    }

    #[test]
    fn controller_supersedes_stale_requests_and_displays_cached_instantly() {
        let mut ctrl = HighlightController::new();
        let list = fake_entity_id(1);

        // First uncached track schedules generation 1.
        let d1 = ctrl.highlight(
            make_track(10, "One"),
            HighlightSource::Pointer {
                list_id: list,
                track_id: 10,
            },
            None,
        );
        assert_eq!(d1, HighlightDecision::ScheduleAnalysis { generation: 1 });
        assert_eq!(ctrl.status(), &PreviewStatus::Loading);

        // Rapidly moving to track 11 supersedes generation 1 with generation 2.
        let d2 = ctrl.highlight(
            make_track(11, "Two"),
            HighlightSource::Pointer {
                list_id: list,
                track_id: 11,
            },
            None,
        );
        assert_eq!(d2, HighlightDecision::ScheduleAnalysis { generation: 2 });

        // Late pointer_leave for track 10 is ignored because track 11 is active.
        assert!(!ctrl.matches_pointer(list, 10));
        assert!(ctrl.matches_pointer(list, 11));

        // Stale result for generation 1 is rejected.
        assert!(!ctrl.apply_result(
            1,
            PreviewStatus::Ready {
                spectrogram: dummy_spec(10),
                from_cache: false,
            }
        ));
        assert_eq!(ctrl.status(), &PreviewStatus::Loading);

        // Fresh result for generation 2 is accepted.
        let spec2 = dummy_spec(11);
        assert!(ctrl.apply_result(
            2,
            PreviewStatus::Ready {
                spectrogram: spec2.clone(),
                from_cache: false,
            }
        ));
        assert_eq!(
            ctrl.status(),
            &PreviewStatus::Ready {
                spectrogram: spec2,
                from_cache: false,
            }
        );

        // Highlighting a cached track returns CachedHit with zero scheduling.
        let cached = dummy_spec(12);
        let d3 = ctrl.highlight(
            make_track(12, "Three"),
            HighlightSource::Keyboard {
                list_id: list,
                track_id: 12,
            },
            Some(cached.clone()),
        );
        assert_eq!(d3, HighlightDecision::CachedHit);
        assert_eq!(
            ctrl.status(),
            &PreviewStatus::Ready {
                spectrogram: cached,
                from_cache: true,
            }
        );

        // Clearing invalidates even the active generation.
        assert!(ctrl.clear());
        assert!(ctrl.current().is_none());
        assert!(!ctrl.apply_result(
            3,
            PreviewStatus::Unavailable(UnavailableReason::MissingFile)
        ));
    }

    #[test]
    fn resolve_local_audio_handles_remote_and_missing_cleanly() {
        let cache = crate::remote_media::CacheStore::in_app_cache(
            &std::env::temp_dir().join("pawse-spectral-test-remote-cache"),
        );
        let media = RemoteMedia::with_cache(cache);

        let remote_locator = music_library::remote::locator(1, "track-abc", "flac");
        assert_eq!(
            resolve_local_audio(&remote_locator, &media),
            Err(UnavailableReason::RemoteUncached)
        );
        assert_eq!(
            resolve_local_audio("pawse-source://invalid", &media),
            Err(UnavailableReason::MissingFile)
        );
        assert_eq!(
            resolve_local_audio("/does/not/exist/track.flac", &media),
            Err(UnavailableReason::MissingFile)
        );
        assert_eq!(
            resolve_local_audio("", &media),
            Err(UnavailableReason::MissingFile)
        );
    }

    #[test]
    fn step_highlight_index_clamps_and_uses_fallback() {
        assert_eq!(step_highlight_index(None, None, 0, 1), None);
        assert_eq!(step_highlight_index(None, None, 5, 1), Some(0));
        assert_eq!(step_highlight_index(None, None, 5, -1), Some(4));
        assert_eq!(step_highlight_index(None, Some(2), 5, 1), Some(3));
        assert_eq!(step_highlight_index(None, Some(2), 5, -1), Some(1));
        assert_eq!(step_highlight_index(Some(0), None, 5, -1), Some(0));
        assert_eq!(step_highlight_index(Some(4), None, 5, 1), Some(4));
        assert_eq!(step_highlight_index(Some(2), None, 5, 1), Some(3));
    }

    #[test]
    fn load_or_analyze_persists_to_sqlite_and_serves_cached_until_file_changes() {
        use std::f32::consts::TAU;
        use std::io::Write;

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("lib.db");
        let wav_path = dir.path().join("track.wav");

        let write_sine_wav = |path: &std::path::Path, hz: f32, secs: usize| {
            let sr = 44_100u32;
            let frames = sr as usize * secs;
            let samples: Vec<i16> = (0..frames)
                .map(|n| (0.75 * (TAU * hz * n as f32 / sr as f32).sin() * 32767.0) as i16)
                .collect();
            let mut f = std::fs::File::create(path).unwrap();
            let data_bytes = (samples.len() * 2) as u32;
            f.write_all(b"RIFF").unwrap();
            f.write_all(&(36 + data_bytes).to_le_bytes()).unwrap();
            f.write_all(b"WAVEfmt ").unwrap();
            f.write_all(&16u32.to_le_bytes()).unwrap();
            f.write_all(&1u16.to_le_bytes()).unwrap();
            f.write_all(&1u16.to_le_bytes()).unwrap();
            f.write_all(&sr.to_le_bytes()).unwrap();
            f.write_all(&(sr * 2).to_le_bytes()).unwrap();
            f.write_all(&2u16.to_le_bytes()).unwrap();
            f.write_all(&16u16.to_le_bytes()).unwrap();
            f.write_all(b"data").unwrap();
            f.write_all(&data_bytes.to_le_bytes()).unwrap();
            for s in samples {
                f.write_all(&s.to_le_bytes()).unwrap();
            }
            f.flush().unwrap();
        };

        write_sine_wav(&wav_path, 440.0, 1);

        let lib = music_library::SqliteLibrary::open_at(&db_path).unwrap();
        let track_id = lib
            .upsert_track(
                &music_library::NewTrack {
                    path: wav_path.to_string_lossy().into_owned(),
                    title: Some("Tone".into()),
                    duration_ms: Some(1_000),
                    ..Default::default()
                },
                None,
                &[],
            )
            .unwrap();
        let repo: Arc<dyn LibraryRepository> = Arc::new(lib);
        let media = RemoteMedia::with_cache(crate::remote_media::CacheStore::in_app_cache(
            &dir.path().join("remote-cache"),
        ));
        let highlighted = HighlightedTrack {
            id: track_id,
            title: "Tone".into(),
            artist: "Synth".into(),
            duration_ms: Some(1_000),
            path: wav_path.to_string_lossy().into_owned(),
            start_offset_ms: 0,
        };
        let cancel = AtomicBool::new(false);

        // First call decodes and saves to SQLite (`from_cache == false`).
        let first = load_or_analyze(&highlighted, &repo, &media, &cancel).unwrap();
        let spec1 = match first {
            PreviewStatus::Ready {
                spectrogram,
                from_cache,
            } => {
                assert!(!from_cache);
                spectrogram
            }
            other => panic!("expected Ready, got {other:?}"),
        };

        // Second call hits SQLite cache (`from_cache == true`) with identical cells.
        let second = load_or_analyze(&highlighted, &repo, &media, &cancel).unwrap();
        match second {
            PreviewStatus::Ready {
                spectrogram,
                from_cache,
            } => {
                assert!(from_cache);
                assert_eq!(spectrogram.cells, spec1.cells);
            }
            other => panic!("expected cached Ready, got {other:?}"),
        }

        // Changing the file size/content invalidates SQLite cache and recomputes.
        write_sine_wav(&wav_path, 4_000.0, 2);
        let third = load_or_analyze(&highlighted, &repo, &media, &cancel).unwrap();
        match third {
            PreviewStatus::Ready {
                spectrogram,
                from_cache,
            } => {
                assert!(!from_cache);
                assert_ne!(spectrogram.cells, spec1.cells);
            }
            other => panic!("expected recomputed Ready, got {other:?}"),
        }
    }
}
