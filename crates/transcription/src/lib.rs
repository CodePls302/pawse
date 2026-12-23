//! Pure-Rust multi-instrument music transcription with YourMT3+
//! (YPTF.MoE+Multi, noPS) running on `tract-onnx`.
//!
//! Pipeline: mono audio → [`frontend::Resampler`] (16 kHz) → ~2 s segments →
//! [`frontend::SpectrogramPlan`] → encoder + greedy 13-channel decoder
//! ([`engine`]) → event tokens → notes with cross-segment ties
//! ([`decode_events`]) → one [`DetectedInstrumentTrack`] per instrument class.
//!
//! The graphs (~190 MB) are downloaded once by [`model_file::ensure`].

pub mod decode_events;
pub mod engine;
pub mod frontend;
pub mod model_file;
pub mod vocab;

use std::sync::atomic::{AtomicBool, AtomicU32};

use spectrum::harmony::{
    DetectedInstrumentTrack, DetectedNote, HarmonyAnalysis, TranscriptionEngine,
};

pub use engine::{Models, default_workers, load_models, unload_models};
pub use model_file::{ModelPaths, TOTAL_DOWNLOAD_BYTES, model_dir, models_cached};

#[derive(Debug, thiserror::Error)]
pub enum TranscribeError {
    #[error("transcription cancelled")]
    Cancelled,
    #[error("could not download the transcription model: {0}")]
    Network(String),
    #[error("the downloaded transcription model failed its checksum")]
    Checksum,
    #[error("transcription model error: {0}")]
    Model(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Options for [`transcribe_mono`].
#[derive(Debug, Clone)]
pub struct TranscribeOptions {
    /// Segments decoded in parallel (`1..=4`; each worker needs ~0.5 GB).
    pub workers: usize,
}

impl Default for TranscribeOptions {
    fn default() -> Self {
        Self {
            workers: default_workers(),
        }
    }
}

/// Multi-instrument transcription of one piece of audio.
#[derive(Debug, Clone, PartialEq)]
pub struct Transcription {
    /// One track per detected instrument class, in MIDI channel order.
    pub instruments: Vec<DetectedInstrumentTrack>,
    /// Every pitched (non-drum) note, sorted by start, then pitch.
    pub notes: Vec<DetectedNote>,
    pub duration_s: f32,
    pub segments: usize,
}

impl Transcription {
    /// Replace `analysis`'s notes with this transcription, keeping its chords, key
    /// and tempo.
    pub fn merge_into(self, analysis: &mut HarmonyAnalysis) {
        analysis.instruments = self.instruments;
        analysis.notes = self.notes;
        analysis.engine = TranscriptionEngine::MultiInstrumentNeural;
    }
}

/// Transcribe mono `samples` at `sample_rate` (resampled to 16 kHz when needed).
/// Progress (`0..=1000`) goes to `progress_permille`; setting `cancel` stops work
/// within one decoder step.
pub fn transcribe_mono(
    models: &Models,
    samples: &[f32],
    sample_rate: u32,
    options: &TranscribeOptions,
    progress_permille: &AtomicU32,
    cancel: &AtomicBool,
) -> Result<Transcription, TranscribeError> {
    let resampled;
    let samples_16k = if sample_rate == frontend::SAMPLE_RATE {
        samples
    } else {
        resampled = frontend::resample_to_16k(samples, sample_rate);
        &resampled[..]
    };
    let rows = engine::transcribe_segments(
        models,
        samples_16k,
        options.workers,
        progress_permille,
        cancel,
    )?;
    Ok(transcription_from_tokens(&rows, samples_16k.len()))
}

/// Notes and instrument tracks from the model's token rows
/// (`rows[segment][channel] = tokens`) for `samples_16k` samples of audio.
pub fn transcription_from_tokens(rows: &[Vec<Vec<i64>>], samples_16k: usize) -> Transcription {
    let duration_s = samples_16k as f64 / f64::from(frontend::SAMPLE_RATE);
    let end_s = rows.len() as f64 * frontend::segment_start_s(1);
    let notes = decode_events::decode_segments(rows, end_s);
    let (instruments, notes) = decode_events::into_tracks(&notes, duration_s);
    Transcription {
        instruments,
        notes,
        duration_s: duration_s as f32,
        segments: rows.len(),
    }
}
