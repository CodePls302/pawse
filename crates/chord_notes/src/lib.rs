#![doc = include_str!("doc.md")]

mod decode;
mod export;
mod roll;

pub use decode::{
    AnalysisMode, AnalysisProgress, DecodeAnalyzeError, Neural, Stage, analyze_audio_source,
    analyze_local_file, analyze_local_file_with_mode,
};
pub use export::{ExportChoice, has_exportable_tracks, midi_file_name};
pub use roll::{format_duration_short, format_timestamp, instrument_rgb, roll_pitch_range};
#[cfg(feature = "multi_instrument")]
pub use transcription;
