//! Background audio file decoder feeding [`spectrum::harmony::HarmonyAnalyzer`].
//!
//! Runs completely off the UI thread, supports CUE sheet track offsets/durations,
//! reports progress in permille (`0..=1000`), and honors immediate cancellation.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use audio_common::AudioSource;
use audio_decoder::Decoder;
use spectrum::harmony::{HarmonyAnalysis, HarmonyAnalyzer};
use spectrum::push_mono_frames;

/// Cap sequential analysis to 15 minutes so pathological multi-hour files don't
/// exhaust memory; normal tracks analyze end-to-end.
const MAX_ANALYSIS_SECS: f64 = 15.0 * 60.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeAnalyzeError {
    Cancelled,
    NotReadable(String),
    NoAudioFrames,
}

impl std::fmt::Display for DecodeAnalyzeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DecodeAnalyzeError::Cancelled => write!(f, "Analysis cancelled"),
            DecodeAnalyzeError::NotReadable(msg) => write!(f, "Could not decode audio: {msg}"),
            DecodeAnalyzeError::NoAudioFrames => write!(f, "No decodable audio samples found"),
        }
    }
}

/// Decode a local audio file and run chord, note, key, and BPM analysis.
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

pub fn analyze_audio_source(
    source: &mut dyn AudioSource,
    start_offset_ms: i32,
    duration_ms: Option<i64>,
    progress_permille: &AtomicU32,
    cancel: &AtomicBool,
) -> Result<HarmonyAnalysis, DecodeAnalyzeError> {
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

    let mut analyzer = HarmonyAnalyzer::new(sample_rate);
    let mut scratch = Vec::new();
    let mut mono = Vec::new();
    let mut frames_read = 0u64;

    progress_permille.store(5, Ordering::Relaxed);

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
        analyzer.push_mono(&mono);
        frames_read += mono.len() as u64;

        if target_frames > 0 {
            // Reserve final 10% for Viterbi chord decoding & note extraction.
            let pct = ((frames_read as f64 / target_frames as f64).clamp(0.0, 1.0) * 900.0) as u32;
            progress_permille.store(pct.max(5), Ordering::Relaxed);
        }
    }

    if cancel.load(Ordering::Relaxed) {
        return Err(DecodeAnalyzeError::Cancelled);
    }
    if frames_read == 0 {
        return Err(DecodeAnalyzeError::NoAudioFrames);
    }

    progress_permille.store(940, Ordering::Relaxed);
    let analysis = analyzer.finish();
    progress_permille.store(1000, Ordering::Relaxed);
    Ok(analysis)
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;
    use std::io::Write;

    use spectrum::harmony::midi_to_hz;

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

    #[test]
    fn decodes_wav_file_and_detects_triad_chords_and_notes() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("triad.wav");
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
    }

    #[test]
    fn cancellation_aborts_cleanly() {
        let progress = AtomicU32::new(0);
        let cancel = AtomicBool::new(true);
        let res = analyze_local_file(Path::new("/nonexistent.wav"), 0, None, &progress, &cancel);
        assert_eq!(res, Err(DecodeAnalyzeError::Cancelled));
    }
}
