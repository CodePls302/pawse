use crate::StreamingSource;
use audio_common::{ReplayGain, StreamParams};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PlaybackState {
    Stopped = 0,
    Playing = 1,
    Paused = 2,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrackLoudness {
    pub tags: bool,
    pub known: Option<ReplayGain>,
}

impl Default for TrackLoudness {
    fn default() -> Self {
        Self {
            tags: true,
            known: None,
        }
    }
}

#[derive(Debug)]
pub struct StreamTrack {
    pub source: StreamingSource,
    pub start_offset: Option<Duration>,
    pub track_duration: Option<Duration>,
    pub loudness: TrackLoudness,
}

/// The track to crossfade into at the end of the current one
/// (`Command::ArmCrossfade`). Local files only: a stream is not armed.
#[derive(Debug, Clone, PartialEq)]
pub struct CrossfadeTrack {
    /// The caller's id for the track, echoed back in
    /// `EngineEvent::CrossfadeStarted` so the caller knows which arm started.
    pub id: i64,
    pub path: PathBuf,
    pub start_offset: Option<Duration>,
    pub track_duration: Option<Duration>,
    pub loudness: TrackLoudness,
    /// The fade the user asked for; the engine may shorten it
    /// (`crossfade::fade_length`).
    pub fade: Duration,
}

#[derive(Debug)]
pub enum Command {
    SetLocalTrack {
        path: PathBuf,
        start_offset: Option<Duration>,
        track_duration: Option<Duration>,
        prepared: bool,
        loudness: TrackLoudness,
    },
    Prepare {
        play: Option<bool>,
        track_duration: Option<Duration>,
    },
    SetStreamTrack(Box<StreamTrack>),
    Play {
        fade_in: bool,
    },
    Pause,
    Seek(f32),
    Stop,
    Fail(String),
    /// `Some`: crossfade into this track when the current one nears its end.
    /// `None`: forget the armed track (the hand-over stays gapless).
    ArmCrossfade(Option<CrossfadeTrack>),
    Shutdown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineEvent {
    Preparing {
        duration: Option<Duration>,
    },
    Loaded {
        params: StreamParams,
        duration: Duration,
    },
    Playing,
    Paused,
    Stopped,
    PositionChanged(Duration),
    TrackEnded,
    /// The armed track started under the fading current one. `Loaded`,
    /// `PositionChanged` and `Playing` of the new track follow; the old one
    /// gets no `TrackEnded`. `id` is the armed `CrossfadeTrack::id`.
    CrossfadeStarted {
        id: i64,
    },
    Buffering(bool),
    Error(String),
}

#[derive(Debug, Clone)]
pub struct TrackInfo {
    pub params: StreamParams,
    pub duration: Duration,
}
