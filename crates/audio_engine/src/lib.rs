mod crossfade;
pub mod engine;
pub mod engine_manager;
pub mod stream;
pub mod types;

pub use audio_decoder::{MediaStream, Superseded, can_stream};
pub use engine::{AudioEngine, EngineCommander, TrackResolver};
pub use engine_manager::EngineManager;
pub use stream::{Interrupt, StreamingSource};
pub use types::{
    Command, CrossfadeTrack, EngineEvent, PlaybackState, StreamTrack, TrackInfo, TrackLoudness,
};
