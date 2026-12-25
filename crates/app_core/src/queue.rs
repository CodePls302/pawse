//! How a queue repeats and where it came from.

use crate::settings::{QueueSourcePersist, RepeatModePersist};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
    StopAfterTrack,
}

/// Where the current queue came from. Used by the UI to decide whether
/// per-track "remove from playlist" controls should be visible.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QueueSource {
    #[default]
    Unknown,
    Playlist(i64),
    AllTracks,
}

impl RepeatMode {
    pub fn cycle(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::StopAfterTrack,
            Self::StopAfterTrack => Self::Off,
        }
    }
}

impl From<RepeatMode> for RepeatModePersist {
    fn from(mode: RepeatMode) -> Self {
        match mode {
            RepeatMode::Off => Self::Off,
            RepeatMode::All => Self::All,
            RepeatMode::One => Self::One,
            RepeatMode::StopAfterTrack => Self::StopAfterTrack,
        }
    }
}

impl From<QueueSource> for QueueSourcePersist {
    fn from(s: QueueSource) -> Self {
        match s {
            QueueSource::Unknown => Self::Unknown,
            QueueSource::Playlist(id) => Self::Playlist(id),
            QueueSource::AllTracks => Self::AllTracks,
        }
    }
}

impl From<RepeatModePersist> for RepeatMode {
    fn from(mode: RepeatModePersist) -> Self {
        match mode {
            RepeatModePersist::Off => Self::Off,
            RepeatModePersist::All => Self::All,
            RepeatModePersist::One => Self::One,
            RepeatModePersist::StopAfterTrack => Self::StopAfterTrack,
        }
    }
}

impl From<QueueSourcePersist> for QueueSource {
    fn from(s: QueueSourcePersist) -> Self {
        match s {
            QueueSourcePersist::Unknown => Self::Unknown,
            QueueSourcePersist::Playlist(id) => Self::Playlist(id),
            QueueSourcePersist::AllTracks => Self::AllTracks,
        }
    }
}
