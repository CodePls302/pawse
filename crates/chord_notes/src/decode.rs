//! Background audio file decoder feeding [`spectrum::harmony::HarmonyAnalyzer`]
//! and, in [`AnalysisMode::MultiInstrumentAi`], YourMT3+ multi-instrument
//! transcription (the `transcription` crate).
//!
//! Runs completely off the UI thread, supports CUE sheet track offsets/durations,
//! reports progress in permille (`0..=1000`) together with the active
//! [`Stage`], and honors immediate cancellation at every stage.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::time::Duration;

use audio_common::AudioSource;
use audio_decoder::Decoder;
use spectrum::harmony::{HarmonyAnalysis, HarmonyAnalyzer};
use spectrum::push_mono_frames;
#[cfg(feature = "multi_instrument")]
use transcription::frontend::Resampler;
#[cfg(feature = "multi_instrument")]
use transcription::{TranscribeError, TranscribeOptions, model_file};

/// Cap sequential analysis to 15 minutes so pathological multi-hour files don't
/// exhaust memory; normal tracks analyze end-to-end.
const MAX_ANALYSIS_SECS: f64 = 15.0 * 60.0;

/// Which analysis to run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnalysisMode {
    /// Chords/key/BPM plus neural per-instrument note transcription (YourMT3+).
    #[default]
    MultiInstrumentAi,
    /// The built-in chord & basic note analyzer only: instant, offline.
    FastChordsAndNotes,
}

/// The step an analysis is currently on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Stage {
    Decoding = 0,
    DownloadingModel = 1,
    LoadingModel = 2,
    Transcribing = 3,
}

impl Stage {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Stage::DownloadingModel,
            2 => Stage::LoadingModel,
            3 => Stage::Transcribing,
            _ => Stage::Decoding,
        }
    }
}

/// Overall progress slices for the multi-instrument pipeline (permille).
#[cfg(feature = "multi_instrument")]
const AI_DECODE_END: u32 = 120;
#[cfg(feature = "multi_instrument")]
const AI_DOWNLOAD_END: u32 = 280;
#[cfg(feature = "multi_instrument")]
const AI_LOAD_END: u32 = 320;

/// What [`AnalysisMode::MultiInstrumentAi`] works with.
#[derive(Debug, Clone, Default)]
pub struct Neural {
    /// Where the YourMT3+ graphs are, or go to when they are missing.
    pub model_dir: Option<PathBuf>,
    /// Segments decoded at the same time, each in about 0.5 GB. `None` for as many as the
    /// processor is good for.
    pub workers: Option<usize>,
}

/// Live progress shared between the worker and the UI.
#[derive(Debug, Default)]
pub struct AnalysisProgress {
    /// Overall progress, `0..=1000`.
    pub permille: AtomicU32,
    stage: AtomicU8,
    /// Progress within the current stage, `0..=1000`.
    pub stage_permille: AtomicU32,
    pub downloaded_bytes: AtomicU64,
    pub download_total_bytes: AtomicU64,
}

impl AnalysisProgress {
    pub fn stage(&self) -> Stage {
        Stage::from_u8(self.stage.load(Ordering::Relaxed))
    }

    fn enter(&self, stage: Stage) {
        self.stage.store(stage as u8, Ordering::Relaxed);
        self.stage_permille.store(0, Ordering::Relaxed);
    }

    /// Set stage progress and map it into `[from, to]` of the overall bar.
    #[cfg(feature = "multi_instrument")]
    fn set(&self, stage_permille: u32, from: u32, to: u32) {
        let p = stage_permille.min(1000);
        self.stage_permille.store(p, Ordering::Relaxed);
        let overall = from + (to - from) * p / 1000;
        self.permille.fetch_max(overall, Ordering::Relaxed);
    }

    /// One-line status for the UI, e.g. `Downloading YourMT3+ model (97 / 190 MB)…`.
    pub fn status_text(&self) -> String {
        match self.stage() {
            Stage::Decoding => "Decoding audio & detecting chords…".to_string(),
            Stage::DownloadingModel => {
                let mb = |b: u64| (b as f64 / 1_000_000.0).round() as u64;
                format!(
                    "Downloading YourMT3+ model ({} / {} MB)…",
                    mb(self.downloaded_bytes.load(Ordering::Relaxed)),
                    mb(self.download_total_bytes.load(Ordering::Relaxed))
                )
            }
            Stage::LoadingModel => "Loading neural model…".to_string(),
            Stage::Transcribing => format!(
                "Transcribing instruments ({}%)…",
                self.stage_permille.load(Ordering::Relaxed) / 10
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeAnalyzeError {
    Cancelled,
    NotReadable(String),
    NoAudioFrames,
    /// Model download, verification, loading or inference failed.
    Transcription(String),
}

impl std::fmt::Display for DecodeAnalyzeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DecodeAnalyzeError::Cancelled => write!(f, "Analysis cancelled"),
            DecodeAnalyzeError::NotReadable(msg) => write!(f, "Could not decode audio: {msg}"),
            DecodeAnalyzeError::NoAudioFrames => write!(f, "No decodable audio samples found"),
            DecodeAnalyzeError::Transcription(msg) => write!(
                f,
                "Multi-instrument transcription failed: {msg}. Try again, or switch to Fast Mode."
            ),
        }
    }
}

#[cfg(feature = "multi_instrument")]
impl From<TranscribeError> for DecodeAnalyzeError {
    fn from(e: TranscribeError) -> Self {
        match e {
            TranscribeError::Cancelled => DecodeAnalyzeError::Cancelled,
            other => DecodeAnalyzeError::Transcription(other.to_string()),
        }
    }
}

/// Decode a local audio file and run chord, note, key, and BPM analysis
/// (Fast Mode).
pub fn analyze_local_file(
    path: &Path,
    start_offset_ms: i32,
    duration_ms: Option<i64>,
    progress_permille: &AtomicU32,
    cancel: &AtomicBool,
) -> Result<HarmonyAnalysis, DecodeAnalyzeError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(DecodeAnalyzeError::Cancelled);
    }
    let mut decoder =
        Decoder::open(path).map_err(|e| DecodeAnalyzeError::NotReadable(e.to_string()))?;
    analyze_audio_source(
        &mut decoder,
        start_offset_ms,
        duration_ms,
        progress_permille,
        cancel,
    )
}

/// Decode a local audio file and analyze it in `mode`.
pub fn analyze_local_file_with_mode(
    path: &Path,
    start_offset_ms: i32,
    duration_ms: Option<i64>,
    mode: AnalysisMode,
    neural: &Neural,
    progress: &AnalysisProgress,
    cancel: &AtomicBool,
) -> Result<HarmonyAnalysis, DecodeAnalyzeError> {
    match mode {
        AnalysisMode::FastChordsAndNotes => {
            progress.enter(Stage::Decoding);
            analyze_local_file(
                path,
                start_offset_ms,
                duration_ms,
                &progress.permille,
                cancel,
            )
        }
        #[cfg(not(feature = "multi_instrument"))]
        AnalysisMode::MultiInstrumentAi => Err(DecodeAnalyzeError::Transcription(format!(
            "it is not part of this build ({neural:?})"
        ))),
        #[cfg(feature = "multi_instrument")]
        AnalysisMode::MultiInstrumentAi => {
            let model_dir = neural.model_dir.as_deref().ok_or_else(|| {
                DecodeAnalyzeError::Transcription("no data directory for the model cache".into())
            })?;
            analyze_multi_instrument(
                path,
                start_offset_ms,
                duration_ms,
                model_dir,
                neural.workers,
                progress,
                cancel,
            )
        }
    }
}

#[cfg(feature = "multi_instrument")]
fn analyze_multi_instrument(
    path: &Path,
    start_offset_ms: i32,
    duration_ms: Option<i64>,
    model_dir: &Path,
    workers: Option<usize>,
    progress: &AnalysisProgress,
    cancel: &AtomicBool,
) -> Result<HarmonyAnalysis, DecodeAnalyzeError> {
    let cancelled = || cancel.load(Ordering::Relaxed);
    if cancelled() {
        return Err(DecodeAnalyzeError::Cancelled);
    }

    // 1. Decode once: chords/key/BPM at the native rate, plus a 16 kHz copy.
    progress.enter(Stage::Decoding);
    let mut decoder =
        Decoder::open(path).map_err(|e| DecodeAnalyzeError::NotReadable(e.to_string()))?;
    let rate = decoder.params().sample_rate;
    let mut analyzer = HarmonyAnalyzer::new(rate.max(1));
    let mut resampler = Resampler::new(rate.max(1));
    let mut samples_16k = Vec::new();
    let frames = decode_mono(
        &mut decoder,
        start_offset_ms,
        duration_ms,
        cancel,
        &mut |fraction| progress.set((fraction * 1000.0) as u32, 0, AI_DECODE_END),
        &mut |mono| {
            analyzer.push_mono(mono);
            resampler.push(mono, &mut samples_16k);
        },
    )?;
    if frames == 0 {
        return Err(DecodeAnalyzeError::NoAudioFrames);
    }
    resampler.finish(&mut samples_16k);
    drop(decoder);
    let mut analysis = analyzer.finish();
    progress.set(1000, 0, AI_DECODE_END);

    // 2. Model files (one-time ~190 MB download).
    if cancelled() {
        return Err(DecodeAnalyzeError::Cancelled);
    }
    if !model_file::models_cached(model_dir) {
        progress.enter(Stage::DownloadingModel);
    }
    let paths = model_file::ensure(
        model_dir,
        &|done, total| {
            progress.downloaded_bytes.store(done, Ordering::Relaxed);
            progress
                .download_total_bytes
                .store(total, Ordering::Relaxed);
            let p = (done * 1000).checked_div(total).unwrap_or(1000) as u32;
            progress.set(p, AI_DECODE_END, AI_DOWNLOAD_END);
        },
        &cancelled,
    )?;

    // 3. Load (cached process-wide after the first run).
    if cancelled() {
        return Err(DecodeAnalyzeError::Cancelled);
    }
    progress.enter(Stage::LoadingModel);
    let models = match transcription::load_models(&paths) {
        Ok(models) => models,
        Err(e) => {
            // A same-size but corrupt file passes the size check; drop it so the
            // next run downloads a fresh copy.
            if let Ok(true) = model_file::discard_if_corrupt(model_dir) {
                log::warn!("chord_notes: removed a corrupt YourMT3+ model file");
            }
            return Err(e.into());
        }
    };
    progress.set(1000, AI_DOWNLOAD_END, AI_LOAD_END);

    // 4. Neural transcription, segments in parallel.
    if cancelled() {
        return Err(DecodeAnalyzeError::Cancelled);
    }
    progress.enter(Stage::Transcribing);
    let segment_permille = AtomicU32::new(0);
    let options = workers.map_or_else(TranscribeOptions::default, |workers| TranscribeOptions {
        workers,
    });
    let done = AtomicBool::new(false);
    let result = std::thread::scope(|scope| {
        let mirror = scope.spawn(|| {
            while !done.load(Ordering::Relaxed) {
                progress.set(segment_permille.load(Ordering::Relaxed), AI_LOAD_END, 1000);
                std::thread::sleep(Duration::from_millis(60));
            }
        });
        let result = transcription::transcribe_mono(
            &models,
            &samples_16k,
            transcription::frontend::SAMPLE_RATE,
            &options,
            &segment_permille,
            cancel,
        );
        done.store(true, Ordering::Relaxed);
        let _ = mirror.join();
        result
    })?;
    if cancelled() {
        return Err(DecodeAnalyzeError::Cancelled);
    }
    result.merge_into(&mut analysis);
    progress.set(1000, AI_LOAD_END, 1000);
    Ok(analysis)
}

/// Fast Mode on any [`AudioSource`].
pub fn analyze_audio_source(
    source: &mut dyn AudioSource,
    start_offset_ms: i32,
    duration_ms: Option<i64>,
    progress_permille: &AtomicU32,
    cancel: &AtomicBool,
) -> Result<HarmonyAnalysis, DecodeAnalyzeError> {
    let sample_rate = source.params().sample_rate;
    let mut analyzer = HarmonyAnalyzer::new(sample_rate.max(1));
    progress_permille.store(5, Ordering::Relaxed);
    let frames = decode_mono(
        source,
        start_offset_ms,
        duration_ms,
        cancel,
        // Reserve final 10% for Viterbi chord decoding & note extraction.
        &mut |fraction| {
            let pct = (fraction * 900.0) as u32;
            progress_permille.store(pct.max(5), Ordering::Relaxed);
        },
        &mut |mono| analyzer.push_mono(mono),
    )?;
    if frames == 0 {
        return Err(DecodeAnalyzeError::NoAudioFrames);
    }

    progress_permille.store(940, Ordering::Relaxed);
    let analysis = analyzer.finish();
    progress_permille.store(1000, Ordering::Relaxed);
    Ok(analysis)
}

/// Decode `source` (honouring a CUE start offset and duration) to mono, handing
/// each block to `sink`. `on_progress` gets the fraction decoded. Returns frames.
fn decode_mono(
    source: &mut dyn AudioSource,
    start_offset_ms: i32,
    duration_ms: Option<i64>,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(f64),
    sink: &mut dyn FnMut(&[f32]),
) -> Result<u64, DecodeAnalyzeError> {
    let params = source.params();
    let sample_rate = params.sample_rate;
    let channels = params.channels.to_u8() as usize;
    if sample_rate == 0 || channels == 0 {
        return Err(DecodeAnalyzeError::NotReadable(
            "Invalid audio stream parameters".into(),
        ));
    }

    let start = Duration::from_millis(start_offset_ms.max(0) as u64);
    let file_dur = source.duration().filter(|d| !d.is_zero());
    let span_dur = duration_ms
        .filter(|&ms| ms > 0)
        .map(|ms| Duration::from_millis(ms as u64))
        .or_else(|| file_dur.map(|d| d.saturating_sub(start)));

    if start > Duration::ZERO
        && let Some(file_dur) = file_dur
    {
        let ratio = (start.as_secs_f64() / file_dur.as_secs_f64()).clamp(0.0, 1.0) as f32;
        let _ = source.seek(ratio);
    }

    let target_frames = span_dur.map_or_else(
        || (MAX_ANALYSIS_SECS * f64::from(sample_rate)) as u64,
        |d| (d.as_secs_f64().min(MAX_ANALYSIS_SECS) * f64::from(sample_rate)).ceil() as u64,
    );

    let mut scratch = Vec::new();
    let mut mono = Vec::new();
    let mut frames_read = 0u64;

    while frames_read < target_frames {
        if cancel.load(Ordering::Relaxed) {
            return Err(DecodeAnalyzeError::Cancelled);
        }
        let batch = match source.next_buffer() {
            Ok(Some(batch)) => batch,
            Ok(None) => break,
            Err(e) => {
                if frames_read == 0 {
                    return Err(DecodeAnalyzeError::NotReadable(e.to_string()));
                }
                break;
            }
        };
        let batch_ch = batch.metadata.channels.to_u8() as usize;
        if batch_ch == 0 {
            continue;
        }
        batch.data.to_f32_into(&mut scratch);
        let batch_frames = scratch.len() / batch_ch;
        let remaining = (target_frames - frames_read) as usize;
        let take = batch_frames.min(remaining);
        if take == 0 {
            break;
        }
        mono.clear();
        push_mono_frames(&scratch, batch_ch, &mut mono, take);
        sink(&mono);
        frames_read += mono.len() as u64;

        if target_frames > 0 {
            on_progress((frames_read as f64 / target_frames as f64).clamp(0.0, 1.0));
        }
    }

    if cancel.load(Ordering::Relaxed) {
        return Err(DecodeAnalyzeError::Cancelled);
    }
    Ok(frames_read)
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;
    use std::io::Write;

    use spectrum::harmony::{TranscriptionEngine, midi_to_hz};

    use super::*;

    fn write_wav_pcm16(path: &Path, sample_rate: u32, samples: &[i16]) {
        let mut f = std::fs::File::create(path).unwrap();
        let data_bytes = (samples.len() * 2) as u32;
        let riff_size = 36 + data_bytes;
        f.write_all(b"RIFF").unwrap();
        f.write_all(&riff_size.to_le_bytes()).unwrap();
        f.write_all(b"WAVE").unwrap();
        f.write_all(b"fmt ").unwrap();
        f.write_all(&16u32.to_le_bytes()).unwrap();
        f.write_all(&1u16.to_le_bytes()).unwrap();
        f.write_all(&1u16.to_le_bytes()).unwrap();
        f.write_all(&sample_rate.to_le_bytes()).unwrap();
        f.write_all(&(sample_rate * 2).to_le_bytes()).unwrap();
        f.write_all(&2u16.to_le_bytes()).unwrap();
        f.write_all(&16u16.to_le_bytes()).unwrap();
        f.write_all(b"data").unwrap();
        f.write_all(&data_bytes.to_le_bytes()).unwrap();
        for &s in samples {
            f.write_all(&s.to_le_bytes()).unwrap();
        }
        f.flush().unwrap();
    }

    fn triad_wav(dir: &Path) -> std::path::PathBuf {
        let wav = dir.join("triad.wav");
        let sr = 44_100u32;
        let total = sr as usize * 2;
        let freqs = [midi_to_hz(60), midi_to_hz(64), midi_to_hz(67)];
        let samples: Vec<i16> = (0..total)
            .map(|n| {
                let t = n as f32 / sr as f32;
                let s: f32 = freqs.iter().map(|&hz| (TAU * hz * t).sin()).sum::<f32>() / 3.0;
                (s * 0.75 * 32767.0) as i16
            })
            .collect();
        write_wav_pcm16(&wav, sr, &samples);
        wav
    }

    #[test]
    fn decodes_wav_file_and_detects_triad_chords_and_notes() {
        let dir = tempfile::tempdir().unwrap();
        let wav = triad_wav(dir.path());

        let progress = AtomicU32::new(0);
        let cancel = AtomicBool::new(false);
        let analysis = analyze_local_file(&wav, 0, Some(2_000), &progress, &cancel).unwrap();
        assert_eq!(progress.load(Ordering::Relaxed), 1000);
        assert!(
            analysis.chords.iter().any(|c| c.symbol() == "C"),
            "expected C major chord, got {:?}",
            analysis.chords
        );
        assert!(
            analysis.notes.iter().any(|n| n.midi == 60),
            "expected C4 (60) note"
        );
        assert_eq!(analysis.engine, TranscriptionEngine::FastHarmonyOnly);
        assert!(analysis.instruments.is_empty());
    }

    #[test]
    fn fast_mode_through_the_mode_entry_point() {
        let dir = tempfile::tempdir().unwrap();
        let wav = triad_wav(dir.path());
        let progress = AnalysisProgress::default();
        let cancel = AtomicBool::new(false);
        let analysis = analyze_local_file_with_mode(
            &wav,
            0,
            None,
            AnalysisMode::FastChordsAndNotes,
            &Neural::default(),
            &progress,
            &cancel,
        )
        .unwrap();
        assert_eq!(progress.permille.load(Ordering::Relaxed), 1000);
        assert_eq!(progress.stage(), Stage::Decoding);
        assert!(analysis.chords.iter().any(|c| c.symbol() == "C"));
    }

    #[test]
    fn cancellation_aborts_cleanly() {
        let progress = AtomicU32::new(0);
        let cancel = AtomicBool::new(true);
        let res = analyze_local_file(Path::new("/nonexistent.wav"), 0, None, &progress, &cancel);
        assert_eq!(res, Err(DecodeAnalyzeError::Cancelled));
    }

    #[cfg(feature = "multi_instrument")]
    #[test]
    fn multi_instrument_mode_cancels_before_touching_the_model() {
        let dir = tempfile::tempdir().unwrap();
        let wav = triad_wav(dir.path());
        let progress = AnalysisProgress::default();
        let cancel = AtomicBool::new(true);
        let res = analyze_multi_instrument(
            &wav,
            0,
            None,
            &dir.path().join("no-models-here"),
            None,
            &progress,
            &cancel,
        );
        assert_eq!(res, Err(DecodeAnalyzeError::Cancelled));
        assert!(!dir.path().join("no-models-here").exists());
    }

    #[test]
    fn status_text_names_each_stage() {
        let p = AnalysisProgress::default();
        assert!(p.status_text().starts_with("Decoding audio"));
        p.enter(Stage::DownloadingModel);
        p.downloaded_bytes.store(97_000_000, Ordering::Relaxed);
        p.download_total_bytes.store(190_204_152, Ordering::Relaxed);
        assert_eq!(p.status_text(), "Downloading YourMT3+ model (97 / 190 MB)…");
        p.enter(Stage::LoadingModel);
        assert_eq!(p.status_text(), "Loading neural model…");
        #[cfg(feature = "multi_instrument")]
        {
            p.enter(Stage::Transcribing);
            p.set(420, AI_LOAD_END, 1000);
            assert_eq!(p.status_text(), "Transcribing instruments (42%)…");
            assert!(p.permille.load(Ordering::Relaxed) > AI_LOAD_END);
        }
    }
}
