//! Pure playlist merge, set-operation, filtering, ordering, and individual-override engine.
//!
//! Kept UI-free so every combination of set mode, metadata filter, deduplication,
//! ordering, and per-track checkbox override is directly unit-tested.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use music_library::Track;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrackOrigin {
    OnlyA,
    OnlyB,
    Both,
}

impl TrackOrigin {
    pub fn badge(self) -> &'static str {
        match self {
            Self::OnlyA => "A",
            Self::OnlyB => "B",
            Self::Both => "A+B",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MergeSetMode {
    /// All tracks from A and B (`A ∪ B`).
    #[default]
    Union,
    /// Only tracks present in both A and B (`A ∩ B`).
    Intersection,
    /// Tracks in A that are not in B (`A \ B`).
    OnlyA,
    /// Tracks in B that are not in A (`B \ A`).
    OnlyB,
    /// Tracks in A or B, but not both (`A △ B`).
    Exclusive,
}

impl MergeSetMode {
    pub const ALL: [Self; 5] = [
        Self::Union,
        Self::Intersection,
        Self::OnlyA,
        Self::OnlyB,
        Self::Exclusive,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Union => "All (A ∪ B)",
            Self::Intersection => "Shared (A ∩ B)",
            Self::OnlyA => "Only A (A \\ B)",
            Self::OnlyB => "Only B (B \\ A)",
            Self::Exclusive => "Exclusive (A △ B)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MergeOrder {
    #[default]
    PreserveAThenB,
    PreserveBThenA,
    Interleave,
    TitleAsc,
    ArtistAsc,
    AlbumAsc,
    YearAsc,
    YearDesc,
    DurationAsc,
    DurationDesc,
    Shuffle,
}

impl MergeOrder {
    pub const ALL: [Self; 11] = [
        Self::PreserveAThenB,
        Self::PreserveBThenA,
        Self::Interleave,
        Self::TitleAsc,
        Self::ArtistAsc,
        Self::AlbumAsc,
        Self::YearAsc,
        Self::YearDesc,
        Self::DurationAsc,
        Self::DurationDesc,
        Self::Shuffle,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::PreserveAThenB => "A then B",
            Self::PreserveBThenA => "B then A",
            Self::Interleave => "Interleave A/B",
            Self::TitleAsc => "Title A–Z",
            Self::ArtistAsc => "Artist A–Z",
            Self::AlbumAsc => "Album A–Z",
            Self::YearAsc => "Year (oldest)",
            Self::YearDesc => "Year (newest)",
            Self::DurationAsc => "Shortest first",
            Self::DurationDesc => "Longest first",
            Self::Shuffle => "Shuffle",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LosslessFilter {
    #[default]
    Any,
    LosslessOnly,
    LossyOnly,
}

impl LosslessFilter {
    pub const ALL: [Self; 3] = [Self::Any, Self::LosslessOnly, Self::LossyOnly];

    pub fn label(self) -> &'static str {
        match self {
            Self::Any => "Any",
            Self::LosslessOnly => "Lossless",
            Self::LossyOnly => "Lossy",
        }
    }
}

/// Rich track entry prepared for merge filtering and preview.
#[derive(Debug, Clone)]
pub struct MergeTrackMeta {
    pub track: Track,
    pub artists: Vec<String>,
    pub album_artists: Vec<String>,
    pub album: Option<String>,
    pub genres: Vec<String>,
    pub source_label: String,
    pub format: Option<String>,
}

impl MergeTrackMeta {
    pub fn primary_artist(&self) -> &str {
        self.artists
            .first()
            .or_else(|| self.album_artists.first())
            .map(String::as_str)
            .unwrap_or("")
    }

    pub fn artist_display(&self) -> String {
        if !self.artists.is_empty() {
            self.artists.join(", ")
        } else {
            self.album_artists.join(", ")
        }
    }

    pub fn is_lossless(&self) -> bool {
        self.format.as_deref().is_some_and(is_lossless_format)
    }

    /// Normalized `(title, primary_artist)` key used for cross-source song deduplication.
    pub fn song_signature(&self) -> (String, String) {
        (
            normalize_key(&self.track.title),
            normalize_key(self.primary_artist()),
        )
    }
}

#[derive(Debug, Clone)]
pub struct MergeCandidate {
    pub meta: MergeTrackMeta,
    pub origin: TrackOrigin,
    pub pos_a: Option<usize>,
    pub pos_b: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeFilter {
    pub set_mode: MergeSetMode,
    pub deduplicate: bool,
    pub include_a: bool,
    pub include_b: bool,
    pub search: String,
    pub genres: HashSet<String>,
    pub artists: HashSet<String>,
    pub albums: HashSet<String>,
    pub sources: HashSet<String>,
    pub formats: HashSet<String>,
    pub lossless: LosslessFilter,
    pub min_year: Option<i32>,
    pub max_year: Option<i32>,
    pub min_duration_secs: Option<u32>,
    pub max_duration_secs: Option<u32>,
    pub liked_only: bool,
    pub available_only: bool,
    pub order: MergeOrder,
    pub shuffle_seed: u64,
}

impl Default for MergeFilter {
    fn default() -> Self {
        Self {
            set_mode: MergeSetMode::Union,
            deduplicate: true,
            include_a: true,
            include_b: true,
            search: String::new(),
            genres: HashSet::new(),
            artists: HashSet::new(),
            albums: HashSet::new(),
            sources: HashSet::new(),
            formats: HashSet::new(),
            lossless: LosslessFilter::Any,
            min_year: None,
            max_year: None,
            min_duration_secs: None,
            max_duration_secs: None,
            liked_only: false,
            available_only: false,
            order: MergeOrder::PreserveAThenB,
            shuffle_seed: 0x517c_c1b7_2722_0a95,
        }
    }
}

impl MergeFilter {
    pub fn has_active_filters(&self) -> bool {
        self.set_mode != MergeSetMode::Union
            || !self.deduplicate
            || !self.include_a
            || !self.include_b
            || !self.search.trim().is_empty()
            || !self.genres.is_empty()
            || !self.artists.is_empty()
            || !self.albums.is_empty()
            || !self.sources.is_empty()
            || !self.formats.is_empty()
            || self.lossless != LosslessFilter::Any
            || self.min_year.is_some()
            || self.max_year.is_some()
            || self.min_duration_secs.is_some()
            || self.max_duration_secs.is_some()
            || self.liked_only
            || self.available_only
            || self.order != MergeOrder::PreserveAThenB
    }
}

/// Dynamic facet values (name, track count) discovered across both source playlists.
#[derive(Debug, Clone, Default)]
pub struct MergeFacets {
    pub genres: Vec<(String, usize)>,
    pub artists: Vec<(String, usize)>,
    pub albums: Vec<(String, usize)>,
    pub sources: Vec<(String, usize)>,
    pub formats: Vec<(String, usize)>,
    pub has_liked: bool,
    pub has_unavailable: bool,
}

#[derive(Debug, Clone)]
pub struct EvaluatedTrack {
    pub candidate: MergeCandidate,
    pub included: bool,
}

#[derive(Debug, Clone, Default)]
pub struct MergeEvaluation {
    pub visible: Vec<EvaluatedTrack>,
    pub selected_count: usize,
    pub total_duration_ms: i64,
}

impl MergeEvaluation {
    pub fn selected_track_ids(&self) -> Vec<i64> {
        self.visible
            .iter()
            .filter(|entry| entry.included)
            .map(|entry| entry.candidate.meta.track.id)
            .collect()
    }
}

/// Extract an uppercase audio format label (e.g. `"FLAC"`, `"MP3"`, `"OPUS"`) from a track path.
pub fn extract_format(path: &str) -> Option<String> {
    if let Some(remote) = music_library::remote::parse(path) {
        let suffix = remote.suffix.trim();
        if !suffix.is_empty() {
            return Some(suffix.to_ascii_uppercase());
        }
    }
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::trim)
        .filter(|e| !e.is_empty() && e.len() <= 8)
        .map(str::to_ascii_uppercase)
}

pub fn is_lossless_format(format: &str) -> bool {
    matches!(
        format.to_ascii_uppercase().as_str(),
        "FLAC" | "WAV" | "AIFF" | "AIF" | "ALAC" | "APE" | "WV" | "DSF" | "DFF" | "PCM" | "TTA"
    )
}

pub fn source_kind_label(kind: &str) -> String {
    match kind.to_ascii_lowercase().as_str() {
        "local" => "Local".to_string(),
        "jellyfin" => "Jellyfin".to_string(),
        "subsonic" => "Subsonic".to_string(),
        "spotify" => "Spotify".to_string(),
        "youtube_music" | "ytmusic" | "youtube" => "YouTube Music".to_string(),
        "dlna" => "DLNA".to_string(),
        "torrent" => "Torrent".to_string(),
        "" => "Local".to_string(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => "Local".to_string(),
            }
        }
    }
}

/// Parse user duration input as seconds. Supports plain seconds (`"180"`) or `mm:ss` (`"3:00"`)
/// or `hh:mm:ss` (`"1:02:30"`).
pub fn parse_duration_secs(raw: &str) -> Option<u32> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(secs) = trimmed.parse::<u32>() {
        return Some(secs);
    }
    let parts: Vec<&str> = trimmed.split(':').collect();
    match parts.as_slice() {
        [m, s] => {
            let mins = m.trim().parse::<u32>().ok()?;
            let secs = s.trim().parse::<u32>().ok()?;
            mins.checked_mul(60)?.checked_add(secs)
        }
        [h, m, s] => {
            let hours = h.trim().parse::<u32>().ok()?;
            let mins = m.trim().parse::<u32>().ok()?;
            let secs = s.trim().parse::<u32>().ok()?;
            hours
                .checked_mul(3600)?
                .checked_add(mins.checked_mul(60)?)?
                .checked_add(secs)
        }
        _ => None,
    }
}

pub fn parse_year(raw: &str) -> Option<i32> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    trimmed.parse::<i32>().ok().filter(|&y| y > 0)
}

pub fn suggested_merge_name(name_a: &str, name_b: &str) -> String {
    let a = name_a.trim();
    let b = name_b.trim();
    match (a.is_empty(), b.is_empty()) {
        (false, false) => format!("{a} + {b}"),
        (false, true) => format!("{a} (Merged)"),
        (true, false) => format!("{b} (Merged)"),
        (true, true) => "Merged Playlist".to_string(),
    }
}

fn normalize_key(s: &str) -> String {
    s.trim().to_ascii_lowercase()
}

/// Combine tracks from Playlist A and Playlist B into candidate records.
///
/// Exact track ID overlaps always merge into `TrackOrigin::Both` (since SQLite's
/// `playlist_tracks` table has a unique constraint on `(playlist_id, track_id)`).
/// When `deduplicate` is `true`, cross-source duplicates sharing the same non-empty
/// normalized `(title, primary_artist)` are also collapsed into a single `TrackOrigin::Both`
/// entry (or kept once within the same playlist).
pub fn build_candidates(
    tracks_a: &[MergeTrackMeta],
    tracks_b: &[MergeTrackMeta],
    deduplicate: bool,
) -> Vec<MergeCandidate> {
    let mut out: Vec<MergeCandidate> = Vec::with_capacity(tracks_a.len() + tracks_b.len());
    let mut by_id: HashMap<i64, usize> = HashMap::new();
    let mut by_sig: HashMap<(String, String), usize> = HashMap::new();

    for (pos_a, meta) in tracks_a.iter().enumerate() {
        let id = meta.track.id;
        if let Some(&idx) = by_id.get(&id) {
            out[idx].pos_a.get_or_insert(pos_a);
            continue;
        }
        let sig = meta.song_signature();
        if deduplicate
            && !sig.0.is_empty()
            && !sig.1.is_empty()
            && let Some(&idx) = by_sig.get(&sig)
        {
            out[idx].pos_a.get_or_insert(pos_a);
            continue;
        }
        let idx = out.len();
        by_id.insert(id, idx);
        if deduplicate && !sig.0.is_empty() && !sig.1.is_empty() {
            by_sig.insert(sig, idx);
        }
        out.push(MergeCandidate {
            meta: meta.clone(),
            origin: TrackOrigin::OnlyA,
            pos_a: Some(pos_a),
            pos_b: None,
        });
    }

    for (pos_b, meta) in tracks_b.iter().enumerate() {
        let id = meta.track.id;
        if let Some(&idx) = by_id.get(&id) {
            if out[idx].origin == TrackOrigin::OnlyA {
                out[idx].origin = TrackOrigin::Both;
            }
            out[idx].pos_b.get_or_insert(pos_b);
            continue;
        }
        let sig = meta.song_signature();
        if deduplicate
            && !sig.0.is_empty()
            && !sig.1.is_empty()
            && let Some(&idx) = by_sig.get(&sig)
        {
            if out[idx].origin == TrackOrigin::OnlyA {
                out[idx].origin = TrackOrigin::Both;
            }
            out[idx].pos_b.get_or_insert(pos_b);
            continue;
        }
        let idx = out.len();
        by_id.insert(id, idx);
        if deduplicate && !sig.0.is_empty() && !sig.1.is_empty() {
            by_sig.insert(sig, idx);
        }
        out.push(MergeCandidate {
            meta: meta.clone(),
            origin: TrackOrigin::OnlyB,
            pos_a: None,
            pos_b: Some(pos_b),
        });
    }

    out
}

/// Extract sorted facet counts from the union of both playlists so filter chips
/// stay stable while the user toggles individual filters.
pub fn compute_facets(tracks_a: &[MergeTrackMeta], tracks_b: &[MergeTrackMeta]) -> MergeFacets {
    let all = build_candidates(tracks_a, tracks_b, false);
    let mut genres: BTreeMap<String, usize> = BTreeMap::new();
    let mut artists: BTreeMap<String, usize> = BTreeMap::new();
    let mut albums: BTreeMap<String, usize> = BTreeMap::new();
    let mut sources: BTreeMap<String, usize> = BTreeMap::new();
    let mut formats: BTreeMap<String, usize> = BTreeMap::new();
    let mut has_liked = false;
    let mut has_unavailable = false;

    for cand in &all {
        if cand.meta.track.liked {
            has_liked = true;
        }
        if !cand.meta.track.available {
            has_unavailable = true;
        }
        for g in &cand.meta.genres {
            if !g.trim().is_empty() {
                *genres.entry(g.clone()).or_default() += 1;
            }
        }
        let mut seen_artists = HashSet::new();
        for a in cand.meta.artists.iter().chain(&cand.meta.album_artists) {
            if !a.trim().is_empty() && seen_artists.insert(a.as_str()) {
                *artists.entry(a.clone()).or_default() += 1;
            }
        }
        if let Some(album) = &cand.meta.album
            && !album.trim().is_empty()
        {
            *albums.entry(album.clone()).or_default() += 1;
        }
        if !cand.meta.source_label.is_empty() {
            *sources.entry(cand.meta.source_label.clone()).or_default() += 1;
        }
        if let Some(fmt) = &cand.meta.format
            && !fmt.is_empty()
        {
            *formats.entry(fmt.clone()).or_default() += 1;
        }
    }

    let sort_desc = |map: BTreeMap<String, usize>| -> Vec<(String, usize)> {
        let mut items: Vec<(String, usize)> = map.into_iter().collect();
        items.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()))
        });
        items
    };

    MergeFacets {
        genres: sort_desc(genres),
        artists: sort_desc(artists),
        albums: sort_desc(albums),
        sources: sort_desc(sources),
        formats: sort_desc(formats),
        has_liked,
        has_unavailable,
    }
}

fn matches_filter(cand: &MergeCandidate, filter: &MergeFilter, search_needle: &str) -> bool {
    let set_ok = match filter.set_mode {
        MergeSetMode::Union => true,
        MergeSetMode::Intersection => cand.origin == TrackOrigin::Both,
        MergeSetMode::OnlyA => cand.origin == TrackOrigin::OnlyA,
        MergeSetMode::OnlyB => cand.origin == TrackOrigin::OnlyB,
        MergeSetMode::Exclusive => cand.origin != TrackOrigin::Both,
    };
    if !set_ok {
        return false;
    }

    let origin_ok = match cand.origin {
        TrackOrigin::OnlyA => filter.include_a,
        TrackOrigin::OnlyB => filter.include_b,
        TrackOrigin::Both => filter.include_a || filter.include_b,
    };
    if !origin_ok {
        return false;
    }

    if filter.liked_only && !cand.meta.track.liked {
        return false;
    }

    if filter.available_only && !cand.meta.track.available {
        return false;
    }

    match filter.lossless {
        LosslessFilter::Any => {}
        LosslessFilter::LosslessOnly => {
            if !cand.meta.is_lossless() {
                return false;
            }
        }
        LosslessFilter::LossyOnly => {
            if cand.meta.format.is_none() || cand.meta.is_lossless() {
                return false;
            }
        }
    }

    if !filter.genres.is_empty() && !cand.meta.genres.iter().any(|g| filter.genres.contains(g)) {
        return false;
    }

    if !filter.artists.is_empty() {
        let matched = cand
            .meta
            .artists
            .iter()
            .chain(&cand.meta.album_artists)
            .any(|a| filter.artists.contains(a));
        if !matched {
            return false;
        }
    }

    if !filter.albums.is_empty() {
        let matched = cand
            .meta
            .album
            .as_ref()
            .is_some_and(|al| filter.albums.contains(al));
        if !matched {
            return false;
        }
    }

    if !filter.sources.is_empty() && !filter.sources.contains(&cand.meta.source_label) {
        return false;
    }

    if !filter.formats.is_empty() {
        let matched = cand
            .meta
            .format
            .as_ref()
            .is_some_and(|fmt| filter.formats.contains(fmt));
        if !matched {
            return false;
        }
    }

    if filter.min_year.is_some() || filter.max_year.is_some() {
        let Some(year) = cand.meta.track.year.filter(|&y| y > 0) else {
            return false;
        };
        if let Some(min_y) = filter.min_year
            && year < min_y
        {
            return false;
        }
        if let Some(max_y) = filter.max_year
            && year > max_y
        {
            return false;
        }
    }

    if filter.min_duration_secs.is_some() || filter.max_duration_secs.is_some() {
        let Some(ms) = cand.meta.track.duration_ms.filter(|&d| d >= 0) else {
            return false;
        };
        let secs = (ms / 1000) as u32;
        if let Some(min_s) = filter.min_duration_secs
            && secs < min_s
        {
            return false;
        }
        if let Some(max_s) = filter.max_duration_secs
            && secs > max_s
        {
            return false;
        }
    }

    if !search_needle.is_empty() {
        let hit = cand
            .meta
            .track
            .title
            .to_ascii_lowercase()
            .contains(search_needle)
            || cand
                .meta
                .artists
                .iter()
                .any(|a| a.to_ascii_lowercase().contains(search_needle))
            || cand
                .meta
                .album_artists
                .iter()
                .any(|a| a.to_ascii_lowercase().contains(search_needle))
            || cand
                .meta
                .album
                .as_deref()
                .is_some_and(|al| al.to_ascii_lowercase().contains(search_needle))
            || cand
                .meta
                .genres
                .iter()
                .any(|g| g.to_ascii_lowercase().contains(search_needle));
        if !hit {
            return false;
        }
    }

    true
}

fn order_candidates(candidates: &mut Vec<MergeCandidate>, order: MergeOrder, seed: u64) {
    match order {
        MergeOrder::PreserveAThenB => {
            candidates.sort_by_key(|c| match (c.pos_a, c.pos_b) {
                (Some(a), _) => (0u8, a),
                (None, Some(b)) => (1u8, b),
                (None, None) => (2u8, usize::MAX),
            });
        }
        MergeOrder::PreserveBThenA => {
            candidates.sort_by_key(|c| match (c.pos_b, c.pos_a) {
                (Some(b), _) => (0u8, b),
                (None, Some(a)) => (1u8, a),
                (None, None) => (2u8, usize::MAX),
            });
        }
        MergeOrder::Interleave => {
            let mut from_a: Vec<MergeCandidate> = Vec::new();
            let mut from_b: Vec<MergeCandidate> = Vec::new();
            for cand in candidates.drain(..) {
                if cand.pos_a.is_some() {
                    from_a.push(cand);
                } else {
                    from_b.push(cand);
                }
            }
            from_a.sort_by_key(|c| c.pos_a.unwrap_or(usize::MAX));
            from_b.sort_by_key(|c| c.pos_b.unwrap_or(usize::MAX));
            let mut ia = from_a.into_iter();
            let mut ib = from_b.into_iter();
            loop {
                let a = ia.next();
                let b = ib.next();
                if a.is_none() && b.is_none() {
                    break;
                }
                if let Some(item) = a {
                    candidates.push(item);
                }
                if let Some(item) = b {
                    candidates.push(item);
                }
            }
        }
        MergeOrder::TitleAsc => {
            candidates.sort_by(|a, b| {
                a.meta
                    .track
                    .title
                    .to_ascii_lowercase()
                    .cmp(&b.meta.track.title.to_ascii_lowercase())
                    .then_with(|| a.meta.track.id.cmp(&b.meta.track.id))
            });
        }
        MergeOrder::ArtistAsc => {
            candidates.sort_by(|a, b| {
                a.meta
                    .primary_artist()
                    .to_ascii_lowercase()
                    .cmp(&b.meta.primary_artist().to_ascii_lowercase())
                    .then_with(|| {
                        a.meta
                            .track
                            .title
                            .to_ascii_lowercase()
                            .cmp(&b.meta.track.title.to_ascii_lowercase())
                    })
                    .then_with(|| a.meta.track.id.cmp(&b.meta.track.id))
            });
        }
        MergeOrder::AlbumAsc => {
            candidates.sort_by(|a, b| {
                let al_a = a.meta.album.as_deref().unwrap_or("");
                let al_b = b.meta.album.as_deref().unwrap_or("");
                al_a.is_empty()
                    .cmp(&al_b.is_empty())
                    .then_with(|| al_a.to_ascii_lowercase().cmp(&al_b.to_ascii_lowercase()))
                    .then_with(|| a.meta.track.disc_number.cmp(&b.meta.track.disc_number))
                    .then_with(|| {
                        a.meta
                            .track
                            .track_number
                            .unwrap_or(i32::MAX)
                            .cmp(&b.meta.track.track_number.unwrap_or(i32::MAX))
                    })
                    .then_with(|| a.meta.track.id.cmp(&b.meta.track.id))
            });
        }
        MergeOrder::YearAsc => {
            candidates.sort_by(|a, b| {
                let ya = a.meta.track.year.filter(|&y| y > 0);
                let yb = b.meta.track.year.filter(|&y| y > 0);
                ya.is_none()
                    .cmp(&yb.is_none())
                    .then_with(|| ya.cmp(&yb))
                    .then_with(|| {
                        a.meta
                            .track
                            .title
                            .to_ascii_lowercase()
                            .cmp(&b.meta.track.title.to_ascii_lowercase())
                    })
            });
        }
        MergeOrder::YearDesc => {
            candidates.sort_by(|a, b| {
                let ya = a.meta.track.year.filter(|&y| y > 0);
                let yb = b.meta.track.year.filter(|&y| y > 0);
                ya.is_none()
                    .cmp(&yb.is_none())
                    .then_with(|| yb.cmp(&ya))
                    .then_with(|| {
                        a.meta
                            .track
                            .title
                            .to_ascii_lowercase()
                            .cmp(&b.meta.track.title.to_ascii_lowercase())
                    })
            });
        }
        MergeOrder::DurationAsc => {
            candidates.sort_by(|a, b| {
                let da = a.meta.track.duration_ms.filter(|&d| d >= 0);
                let db = b.meta.track.duration_ms.filter(|&d| d >= 0);
                da.is_none()
                    .cmp(&db.is_none())
                    .then_with(|| da.cmp(&db))
                    .then_with(|| a.meta.track.id.cmp(&b.meta.track.id))
            });
        }
        MergeOrder::DurationDesc => {
            candidates.sort_by(|a, b| {
                let da = a.meta.track.duration_ms.filter(|&d| d >= 0);
                let db = b.meta.track.duration_ms.filter(|&d| d >= 0);
                da.is_none()
                    .cmp(&db.is_none())
                    .then_with(|| db.cmp(&da))
                    .then_with(|| a.meta.track.id.cmp(&b.meta.track.id))
            });
        }
        MergeOrder::Shuffle => {
            // Deterministic seeded hash order so toggling filters doesn't jump rows unpredictably
            // until the user explicitly requests a new shuffle seed.
            candidates.sort_by_key(|c| splitmix64((c.meta.track.id as u64) ^ seed));
        }
    }
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// Evaluate all filters, ordering, and individual checkbox overrides into the live preview
/// and final track list.
pub fn evaluate_merge(
    tracks_a: &[MergeTrackMeta],
    tracks_b: &[MergeTrackMeta],
    filter: &MergeFilter,
    overrides: &HashMap<i64, bool>,
) -> MergeEvaluation {
    let candidates = build_candidates(tracks_a, tracks_b, filter.deduplicate);
    let needle = filter.search.trim().to_ascii_lowercase();
    let mut filtered: Vec<MergeCandidate> = candidates
        .into_iter()
        .filter(|cand| matches_filter(cand, filter, &needle))
        .collect();

    order_candidates(&mut filtered, filter.order, filter.shuffle_seed);

    let mut selected_count = 0usize;
    let mut total_duration_ms = 0i64;
    let visible = filtered
        .into_iter()
        .map(|candidate| {
            let included = overrides
                .get(&candidate.meta.track.id)
                .copied()
                .unwrap_or(true);
            if included {
                selected_count += 1;
                if let Some(ms) = candidate.meta.track.duration_ms
                    && ms > 0
                {
                    total_duration_ms += ms;
                }
            }
            EvaluatedTrack {
                candidate,
                included,
            }
        })
        .collect();

    MergeEvaluation {
        visible,
        selected_count,
        total_duration_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::too_many_arguments)]
    fn mk_track(
        id: i64,
        title: &str,
        artist: &str,
        album: Option<&str>,
        genres: &[&str],
        year: Option<i32>,
        duration_secs: Option<i64>,
        liked: bool,
        path: &str,
        source_label: &str,
    ) -> MergeTrackMeta {
        MergeTrackMeta {
            track: Track {
                id,
                path: path.to_string(),
                title: title.to_string(),
                album_id: album.map(|_| id * 10),
                track_number: Some(id as i32),
                disc_number: 1,
                duration_ms: duration_secs.map(|s| s * 1000),
                year,
                cover_art_id: None,
                start_offset_ms: 0,
                liked,
                bitrate: Some(320),
                is_cue: false,
                available: true,
            },
            artists: vec![artist.to_string()],
            album_artists: vec![artist.to_string()],
            album: album.map(str::to_string),
            genres: genres.iter().map(|g| (*g).to_string()).collect(),
            source_label: source_label.to_string(),
            format: extract_format(path),
        }
    }

    fn sample_playlists() -> (Vec<MergeTrackMeta>, Vec<MergeTrackMeta>) {
        let t1 = mk_track(
            1,
            "Midnight City",
            "M83",
            Some("Hurry Up, We're Dreaming"),
            &["Synthpop", "Electronic"],
            Some(2011),
            Some(243),
            true,
            "/music/m83.flac",
            "Local",
        );
        let t2 = mk_track(
            2,
            "Time",
            "Hans Zimmer",
            Some("Inception"),
            &["Soundtrack"],
            Some(2010),
            Some(275),
            false,
            "/music/time.mp3",
            "Local",
        );
        let t3 = mk_track(
            3,
            "Nightcall",
            "Kavinsky",
            Some("OutRun"),
            &["Synthwave", "Electronic"],
            Some(2013),
            Some(258),
            true,
            "pawse-source://2/kavinsky.opus",
            "Jellyfin",
        );
        let t4 = mk_track(
            4,
            "Resonance",
            "HOME",
            Some("Odyssey"),
            &["Synthwave"],
            Some(2014),
            Some(212),
            false,
            "pawse-source://3/home.m4a",
            "Spotify",
        );
        // Same song as t1 (title + artist) from another source with different track_id
        let t5_dup_of_t1 = mk_track(
            5,
            "Midnight City",
            "M83",
            Some("Hurry Up, We're Dreaming"),
            &["Synthpop"],
            Some(2011),
            Some(243),
            false,
            "pawse-source://3/m83.m4a",
            "Spotify",
        );
        (vec![t1, t2.clone(), t3], vec![t2, t4, t5_dup_of_t1])
    }

    #[test]
    fn set_modes_union_intersection_diff_and_exclusive() {
        let (a, b) = sample_playlists();
        let overrides = HashMap::new();

        // Deduplicate ON collapses t5 into t1 (Both), while t2 is exact ID Both.
        let mut f = MergeFilter::default();
        assert_eq!(
            evaluate_merge(&a, &b, &f, &overrides).selected_track_ids(),
            vec![1, 2, 3, 4]
        );

        f.set_mode = MergeSetMode::Intersection;
        assert_eq!(
            evaluate_merge(&a, &b, &f, &overrides).selected_track_ids(),
            vec![1, 2]
        );

        f.set_mode = MergeSetMode::OnlyA;
        assert_eq!(
            evaluate_merge(&a, &b, &f, &overrides).selected_track_ids(),
            vec![3]
        );

        f.set_mode = MergeSetMode::OnlyB;
        assert_eq!(
            evaluate_merge(&a, &b, &f, &overrides).selected_track_ids(),
            vec![4]
        );

        f.set_mode = MergeSetMode::Exclusive;
        assert_eq!(
            evaluate_merge(&a, &b, &f, &overrides).selected_track_ids(),
            vec![3, 4]
        );

        // Deduplicate OFF keeps t5 (different track_id) separate as OnlyB
        f.deduplicate = false;
        f.set_mode = MergeSetMode::Union;
        assert_eq!(
            evaluate_merge(&a, &b, &f, &overrides).selected_track_ids(),
            vec![1, 2, 3, 4, 5]
        );
        f.set_mode = MergeSetMode::Intersection;
        assert_eq!(
            evaluate_merge(&a, &b, &f, &overrides).selected_track_ids(),
            vec![2]
        );
    }

    #[test]
    fn rich_metadata_filters_compose_cleanly() {
        let (a, b) = sample_playlists();
        let overrides = HashMap::new();

        // Genre filter
        let mut f = MergeFilter::default();
        f.genres.insert("Synthwave".into());
        assert_eq!(
            evaluate_merge(&a, &b, &f, &overrides).selected_track_ids(),
            vec![3, 4]
        );

        // Artist filter
        let mut f = MergeFilter::default();
        f.artists.insert("M83".into());
        assert_eq!(
            evaluate_merge(&a, &b, &f, &overrides).selected_track_ids(),
            vec![1]
        );

        // Album filter
        let mut f = MergeFilter::default();
        f.albums.insert("Odyssey".into());
        assert_eq!(
            evaluate_merge(&a, &b, &f, &overrides).selected_track_ids(),
            vec![4]
        );

        // Year range
        let f = MergeFilter {
            min_year: Some(2012),
            max_year: Some(2013),
            ..Default::default()
        };
        assert_eq!(
            evaluate_merge(&a, &b, &f, &overrides).selected_track_ids(),
            vec![3]
        );

        // Duration range (in seconds)
        let mut f = MergeFilter {
            min_duration_secs: Some(250),
            ..Default::default()
        };
        assert_eq!(
            evaluate_merge(&a, &b, &f, &overrides).selected_track_ids(),
            vec![2, 3]
        );
        f.max_duration_secs = Some(260);
        assert_eq!(
            evaluate_merge(&a, &b, &f, &overrides).selected_track_ids(),
            vec![3]
        );

        // Liked only
        let f = MergeFilter {
            liked_only: true,
            ..Default::default()
        };
        assert_eq!(
            evaluate_merge(&a, &b, &f, &overrides).selected_track_ids(),
            vec![1, 3]
        );

        // Source & format & lossless filters
        let mut f = MergeFilter::default();
        f.sources.insert("Jellyfin".into());
        assert_eq!(
            evaluate_merge(&a, &b, &f, &overrides).selected_track_ids(),
            vec![3]
        );

        let mut f = MergeFilter::default();
        f.formats.insert("FLAC".into());
        assert_eq!(
            evaluate_merge(&a, &b, &f, &overrides).selected_track_ids(),
            vec![1]
        );

        let mut f = MergeFilter {
            lossless: LosslessFilter::LosslessOnly,
            ..Default::default()
        };
        assert_eq!(
            evaluate_merge(&a, &b, &f, &overrides).selected_track_ids(),
            vec![1]
        );
        f.lossless = LosslessFilter::LossyOnly;
        assert_eq!(
            evaluate_merge(&a, &b, &f, &overrides).selected_track_ids(),
            vec![2, 3, 4]
        );

        // Search across title, artist, album, genre
        let mut f = MergeFilter {
            search: "inception".into(),
            ..Default::default()
        };
        assert_eq!(
            evaluate_merge(&a, &b, &f, &overrides).selected_track_ids(),
            vec![2]
        );
        f.search = "electronic".into();
        assert_eq!(
            evaluate_merge(&a, &b, &f, &overrides).selected_track_ids(),
            vec![1, 3]
        );

        // Per-playlist origin toggles
        let mut f = MergeFilter {
            include_b: false,
            ..Default::default()
        };
        assert_eq!(
            evaluate_merge(&a, &b, &f, &overrides).selected_track_ids(),
            vec![1, 2, 3]
        );
        f.include_a = false;
        assert!(
            evaluate_merge(&a, &b, &f, &overrides)
                .selected_track_ids()
                .is_empty()
        );
    }

    #[test]
    fn ordering_and_individual_overrides() {
        let (a, b) = sample_playlists();
        let mut overrides = HashMap::new();
        overrides.insert(2, false);

        let mut f = MergeFilter {
            order: MergeOrder::TitleAsc,
            ..Default::default()
        };
        let eval = evaluate_merge(&a, &b, &f, &overrides);
        assert_eq!(eval.visible.len(), 4);
        assert_eq!(eval.selected_count, 3);
        // Titles: Midnight City (1), Nightcall (3), Resonance (4), [Time (2) unchecked]
        assert_eq!(eval.selected_track_ids(), vec![1, 3, 4]);

        f.order = MergeOrder::Interleave;
        let eval = evaluate_merge(&a, &b, &f, &HashMap::new());
        // from_a = [1, 2, 3], from_b (only in B) = [4] -> [1, 4, 2, 3]
        assert_eq!(eval.selected_track_ids(), vec![1, 4, 2, 3]);

        f.order = MergeOrder::DurationAsc;
        assert_eq!(
            evaluate_merge(&a, &b, &f, &HashMap::new()).selected_track_ids(),
            vec![4, 1, 3, 2]
        );

        f.order = MergeOrder::YearDesc;
        assert_eq!(
            evaluate_merge(&a, &b, &f, &HashMap::new()).selected_track_ids(),
            vec![4, 3, 1, 2]
        );

        f.order = MergeOrder::Shuffle;
        let s1 = evaluate_merge(&a, &b, &f, &HashMap::new()).selected_track_ids();
        assert_eq!(s1.len(), 4);
        f.shuffle_seed = 42;
        let s2 = evaluate_merge(&a, &b, &f, &HashMap::new()).selected_track_ids();
        assert_eq!(s2.len(), 4);
    }

    #[test]
    fn duration_parsing_supports_seconds_and_mm_ss() {
        assert_eq!(parse_duration_secs(""), None);
        assert_eq!(parse_duration_secs("180"), Some(180));
        assert_eq!(parse_duration_secs("3:05"), Some(185));
        assert_eq!(parse_duration_secs("1:02:03"), Some(3723));
        assert_eq!(parse_duration_secs("abc"), None);
    }
}
