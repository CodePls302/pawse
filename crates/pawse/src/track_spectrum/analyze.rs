//! Fast, bounded-budget offline spectral analysis of a local audio file.
//!
//! Uses Pawse's existing [`audio_decoder::Decoder`] and [`spectrum::SpectrogramBuilder`]
//! to compute an 80 × 28 time × log-frequency spectrogram in tens of milliseconds
//! without affecting live audio playback.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, UNIX_EPOCH};

use audio_common::AudioSource;
use audio_decoder::Decoder;
use spectrum::{
    SPECTROGRAM_BANDS, SPECTROGRAM_FFT_SIZE, SPECTROGRAM_SLICES, SpectrogramBuilder,
    TrackSpectrogram, push_mono_frames,
};

/// Bump whenever spectrogram parameters or normalization change so cached rows
/// in SQLite are automatically invalidated.
pub const SPECTROGRAM_VERSION: u32 = 1;

const ANALYSIS_BUDGET: Duration = Duration::from_millis(1_200);
const SEQUENTIAL_THRESHOLD: Duration = Duration::from_secs(10);
const MAX_SEQUENTIAL_SECS: f64 = 90.0;
const MAX_BUFFERS_PER_SLICE: usize = 8;
const MIN_SEEK_SLICES: usize = 4;
const SLOW_FORMAT_PROBES: usize = 16;
const SLOW_TO_SEEK: [&str; 3] = ["ape", "dsf", "dff"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FileFingerprint {
    pub mtime_secs: i64,
    pub size: i64,
}

impl FileFingerprint {
    pub fn of_path(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_file() {
            return None;
        }
        let mtime_secs = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs() as i64);
        let size = i64::try_from(meta.len()).unwrap_or(i64::MAX);
        Some(Self { mtime_secs, size })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnalyzeError {
    Cancelled,
    DecodeFailed,
}

/// Computes a [`TrackSpectrogram`] from a local audio file.
///
/// Honors `start_offset_ms` and `duration_ms` for CUE sheet tracks and checks
/// `cancel` continuously so rapidly scrolling past a track aborts work promptly.
pub fn analyze_file(
    path: &Path,
    start_offset_ms: i32,
    duration_ms: Option<i64>,
    cancel: &AtomicBool,
) -> Result<TrackSpectrogram, AnalyzeError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(AnalyzeError::Cancelled);
    }

    let mut decoder = Decoder::open(path).map_err(|_| AnalyzeError::DecodeFailed)?;
    let slow_seek = is_slow_to_seek(path);
    analyze_source(
        &mut decoder,
        start_offset_ms,
        duration_ms,
        slow_seek,
        cancel,
    )
}

pub fn analyze_source(
    source: &mut dyn AudioSource,
    start_offset_ms: i32,
    duration_ms: Option<i64>,
    slow_seek: bool,
    cancel: &AtomicBool,
) -> Result<TrackSpectrogram, AnalyzeError> {
    let params = source.params();
    let sample_rate = params.sample_rate;
    let channels = params.channels.to_u8() as usize;
    if sample_rate == 0 || channels == 0 {
        return Err(AnalyzeError::DecodeFailed);
    }

    let start = Duration::from_millis(start_offset_ms.max(0) as u64);
    let file_dur = source.duration().filter(|d| !d.is_zero());
    let span_dur = duration_ms
        .filter(|&ms| ms > 0)
        .map(|ms| Duration::from_millis(ms as u64))
        .or_else(|| file_dur.map(|d| d.saturating_sub(start)));

    let deadline = Instant::now() + ANALYSIS_BUDGET;

    if let (Some(file_dur), Some(track_dur)) = (file_dur, span_dur)
        && track_dur > SEQUENTIAL_THRESHOLD
    {
        match analyze_seek_sampled(
            source,
            sample_rate,
            channels,
            start,
            track_dur,
            file_dur,
            slow_seek,
            deadline,
            cancel,
        ) {
            Ok(Some(spec)) => return Ok(spec),
            Ok(None) => {
                // Seek unsupported or yielded too few slices — fall back to sequential scan.
                let _ = source.seek(fraction(start, file_dur));
            }
            Err(e) => return Err(e),
        }
    }

    analyze_sequential(
        source,
        sample_rate,
        channels,
        start,
        span_dur,
        file_dur,
        deadline,
        cancel,
    )
}

#[allow(clippy::too_many_arguments)]
fn analyze_seek_sampled(
    source: &mut dyn AudioSource,
    sample_rate: u32,
    channels: usize,
    start: Duration,
    track_dur: Duration,
    file_dur: Duration,
    slow_seek: bool,
    deadline: Instant,
    cancel: &AtomicBool,
) -> Result<Option<TrackSpectrogram>, AnalyzeError> {
    let mut builder =
        SpectrogramBuilder::new(SPECTROGRAM_SLICES, SPECTROGRAM_BANDS, SPECTROGRAM_FFT_SIZE);
    let fft_size = builder.fft_size();
    let probe_indices: Vec<usize> = if slow_seek {
        (0..SLOW_FORMAT_PROBES)
            .map(|i| {
                ((i as f32 / (SLOW_FORMAT_PROBES - 1) as f32) * (SPECTROGRAM_SLICES - 1) as f32)
                    .round() as usize
            })
            .collect()
    } else {
        (0..SPECTROGRAM_SLICES).collect()
    };

    let mut populated = vec![false; SPECTROGRAM_SLICES];
    let mut populated_count = 0usize;
    let mut scratch = Vec::new();
    let mut mono = Vec::with_capacity(fft_size);

    for (attempt, &slice_idx) in probe_indices.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(AnalyzeError::Cancelled);
        }
        if Instant::now() >= deadline && populated_count >= MIN_SEEK_SLICES {
            break;
        }
        let t = (slice_idx as f64 + 0.5) / SPECTROGRAM_SLICES as f64;
        let target = start + track_dur.mul_f64(t);
        if source.seek(fraction(target, file_dur)).is_err() {
            if attempt == 0 {
                return Ok(None);
            }
            continue;
        }

        mono.clear();
        let mut buffers_read = 0usize;
        while mono.len() < fft_size && buffers_read < MAX_BUFFERS_PER_SLICE {
            if cancel.load(Ordering::Relaxed) {
                return Err(AnalyzeError::Cancelled);
            }
            match source.next_buffer() {
                Ok(Some(batch)) => {
                    buffers_read += 1;
                    let batch_ch = batch.metadata.channels.to_u8() as usize;
                    if batch_ch == 0 || batch.metadata.sample_rate != sample_rate {
                        continue;
                    }
                    batch.data.to_f32_into(&mut scratch);
                    push_mono_frames(&scratch, batch_ch, &mut mono, fft_size);
                }
                Ok(None) | Err(_) => break,
            }
        }

        if !mono.is_empty() {
            builder.analyze_slice(slice_idx, &mono, sample_rate);
            populated[slice_idx] = true;
            populated_count += 1;
        }
    }

    if populated_count < MIN_SEEK_SLICES {
        return Ok(None);
    }

    builder.interpolate_missing_slices(&populated);
    let _ = channels;
    Ok(Some(
        builder.finish(track_dur.as_millis() as u64, sample_rate),
    ))
}

#[allow(clippy::too_many_arguments)]
fn analyze_sequential(
    source: &mut dyn AudioSource,
    sample_rate: u32,
    channels: usize,
    start: Duration,
    span_dur: Option<Duration>,
    file_dur: Option<Duration>,
    deadline: Instant,
    cancel: &AtomicBool,
) -> Result<TrackSpectrogram, AnalyzeError> {
    if start > Duration::ZERO
        && let Some(file_dur) = file_dur
    {
        let _ = source.seek(fraction(start, file_dur));
    }

    let mut builder =
        SpectrogramBuilder::new(SPECTROGRAM_SLICES, SPECTROGRAM_BANDS, SPECTROGRAM_FFT_SIZE);
    let fft_size = builder.fft_size();
    let max_frames = span_dur.map_or_else(
        || (MAX_SEQUENTIAL_SECS * f64::from(sample_rate)) as u64,
        |d| {
            let secs = d.as_secs_f64().min(MAX_SEQUENTIAL_SECS);
            (secs * f64::from(sample_rate)).ceil() as u64
        },
    );

    let mut scratch = Vec::new();
    let mut ring: VecDeque<f32> = VecDeque::with_capacity(fft_size);
    let mut window_buf = Vec::with_capacity(fft_size);
    let mut frames_seen = 0u64;
    let mut sampled_frames: Vec<Vec<f32>> = Vec::with_capacity(SPECTROGRAM_SLICES);

    let stride = if let Some(dur) = span_dur {
        let total = (dur.as_secs_f64().min(MAX_SEQUENTIAL_SECS) * f64::from(sample_rate)).max(1.0);
        (total / SPECTROGRAM_SLICES as f64).max(1.0)
    } else {
        (fft_size as f64).max(1.0)
    };
    let mut next_capture = (stride * 0.5).max(1.0);

    let mut last_mono_count = 0usize;
    let mut mono_chunk = Vec::new();

    while frames_seen < max_frames {
        if cancel.load(Ordering::Relaxed) {
            return Err(AnalyzeError::Cancelled);
        }
        if Instant::now() >= deadline && !sampled_frames.is_empty() {
            break;
        }
        let batch = match source.next_buffer() {
            Ok(Some(batch)) => batch,
            Ok(None) => break,
            Err(_) => {
                if sampled_frames.is_empty() && ring.is_empty() {
                    return Err(AnalyzeError::DecodeFailed);
                }
                break;
            }
        };
        let batch_ch = batch.metadata.channels.to_u8() as usize;
        if batch_ch == 0 {
            continue;
        }
        batch.data.to_f32_into(&mut scratch);
        mono_chunk.clear();
        let batch_frames = scratch.len() / batch_ch;
        push_mono_frames(&scratch, batch_ch, &mut mono_chunk, batch_frames);

        for &sample in &mono_chunk {
            if ring.len() == fft_size {
                ring.pop_front();
            }
            ring.push_back(sample);
            frames_seen += 1;

            if frames_seen as f64 >= next_capture && ring.len() >= fft_size.min(256) {
                window_buf.clear();
                window_buf.extend(ring.iter().copied());
                sampled_frames.push(builder.analyze_frame(&window_buf, sample_rate));
                next_capture += stride;
                if sampled_frames.len() >= SPECTROGRAM_SLICES * 2 {
                    break;
                }
            }
            if frames_seen >= max_frames {
                break;
            }
        }
        last_mono_count = mono_chunk.len();
    }
    let _ = (channels, last_mono_count);

    if sampled_frames.is_empty() {
        if ring.is_empty() {
            return Err(AnalyzeError::DecodeFailed);
        }
        window_buf.clear();
        window_buf.extend(ring.iter().copied());
        sampled_frames.push(builder.analyze_frame(&window_buf, sample_rate));
    }

    builder.set_resampled_frames(&sampled_frames);
    let out_duration_ms = span_dur.map_or_else(
        || (frames_seen as f64 / f64::from(sample_rate) * 1000.0).round() as u64,
        |d| d.as_millis() as u64,
    );
    Ok(builder.finish(out_duration_ms, sample_rate))
}

fn fraction(position: Duration, file: Duration) -> f32 {
    if file.is_zero() {
        return 0.0;
    }
    (position.as_secs_f64() / file.as_secs_f64()).clamp(0.0, 1.0) as f32
}

fn is_slow_to_seek(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| SLOW_TO_SEEK.iter().any(|s| ext.eq_ignore_ascii_case(s)))
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;
    use std::io::Write;

    use spectrum::band_for_hz;
    use tempfile::NamedTempFile;

    use super::*;

    fn write_wav_pcm16(path: &Path, sample_rate: u32, channels: u16, samples: &[i16]) {
        let mut f = std::fs::File::create(path).unwrap();
        let data_bytes = (samples.len() * 2) as u32;
        let byte_rate = sample_rate * u32::from(channels) * 2;
        let block_align = channels * 2;
        let riff_size = 36 + data_bytes;

        f.write_all(b"RIFF").unwrap();
        f.write_all(&riff_size.to_le_bytes()).unwrap();
        f.write_all(b"WAVE").unwrap();
        f.write_all(b"fmt ").unwrap();
        f.write_all(&16u32.to_le_bytes()).unwrap();
        f.write_all(&1u16.to_le_bytes()).unwrap(); // PCM
        f.write_all(&channels.to_le_bytes()).unwrap();
        f.write_all(&sample_rate.to_le_bytes()).unwrap();
        f.write_all(&byte_rate.to_le_bytes()).unwrap();
        f.write_all(&block_align.to_le_bytes()).unwrap();
        f.write_all(&16u16.to_le_bytes()).unwrap();
        f.write_all(b"data").unwrap();
        f.write_all(&data_bytes.to_le_bytes()).unwrap();
        for &s in samples {
            f.write_all(&s.to_le_bytes()).unwrap();
        }
        f.flush().unwrap();
    }

    #[test]
    fn analyzes_real_wav_file_and_detects_frequency_transition() {
        let dir = tempfile::tempdir().unwrap();
        let wav_path = dir.path().join("tone.wav");
        let sample_rate = 44_100u32;
        let total_secs = 2usize;
        let total_frames = sample_rate as usize * total_secs;
        let mut samples = Vec::with_capacity(total_frames * 2);
        for n in 0..total_frames {
            // First half 200 Hz, second half 4000 Hz (stereo).
            let hz = if n < total_frames / 2 { 200.0 } else { 4_000.0 };
            let v = (0.75 * (TAU * hz * n as f32 / sample_rate as f32).sin() * 32767.0) as i16;
            samples.push(v);
            samples.push(v);
        }
        write_wav_pcm16(&wav_path, sample_rate, 2, &samples);

        let cancel = AtomicBool::new(false);
        let spec = analyze_file(&wav_path, 0, Some(2_000), &cancel).unwrap();
        assert!(spec.is_valid());
        assert_eq!(spec.slices as usize, SPECTROGRAM_SLICES);
        assert_eq!(spec.bands as usize, SPECTROGRAM_BANDS);
        assert_eq!(spec.sample_rate, sample_rate);

        let low_band = band_for_hz(200.0, SPECTROGRAM_BANDS);
        let high_band = band_for_hz(4_000.0, SPECTROGRAM_BANDS);
        let early_slice = SPECTROGRAM_SLICES / 4;
        let late_slice = (SPECTROGRAM_SLICES * 3) / 4;
        assert!(
            spec.value(early_slice, low_band) > 0.7,
            "expected strong 200 Hz in early slice, got {}",
            spec.value(early_slice, low_band)
        );
        assert!(
            spec.value(late_slice, high_band) > 0.7,
            "expected strong 4 kHz in late slice, got {}",
            spec.value(late_slice, high_band)
        );
    }

    #[test]
    fn analyzes_long_wav_via_seek_sampled_fast_path() {
        let dir = tempfile::tempdir().unwrap();
        let wav_path = dir.path().join("long.wav");
        let sample_rate = 22_050u32;
        let total_secs = 14usize;
        let total_frames = sample_rate as usize * total_secs;
        let samples: Vec<i16> = (0..total_frames)
            .map(|n| (0.8 * (TAU * 1_000.0 * n as f32 / sample_rate as f32).sin() * 32767.0) as i16)
            .collect();
        write_wav_pcm16(&wav_path, sample_rate, 1, &samples);

        let cancel = AtomicBool::new(false);
        let spec = analyze_file(&wav_path, 0, Some(14_000), &cancel).unwrap();
        assert!(spec.is_valid());
        let expected_band = band_for_hz(1_000.0, SPECTROGRAM_BANDS);
        assert!(spec.value(SPECTROGRAM_SLICES / 2, expected_band) > 0.85);
    }

    #[test]
    fn missing_and_corrupt_files_fail_cleanly_and_cancel_aborts() {
        let cancel = AtomicBool::new(false);
        let missing = Path::new("/nonexistent/pawse-spectral-test-missing.flac");
        assert_eq!(
            analyze_file(missing, 0, None, &cancel),
            Err(AnalyzeError::DecodeFailed)
        );
        assert_eq!(FileFingerprint::of_path(missing), None);

        let mut corrupt = NamedTempFile::new().unwrap();
        corrupt.write_all(b"not valid audio bytes").unwrap();
        assert_eq!(
            analyze_file(corrupt.path(), 0, None, &cancel),
            Err(AnalyzeError::DecodeFailed)
        );
        assert!(FileFingerprint::of_path(corrupt.path()).is_some());

        cancel.store(true, Ordering::Relaxed);
        assert_eq!(
            analyze_file(corrupt.path(), 0, None, &cancel),
            Err(AnalyzeError::Cancelled)
        );
    }
}
