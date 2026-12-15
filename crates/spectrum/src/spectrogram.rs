//! Offline time × log-frequency spectrogram computation for track previews.
//!
//! Produces a compact `slices × bands` quantized grid (`u8`, `0..=255`) spanning
//! [`SPECTROGRAM_MIN_HZ`]..=[`SPECTROGRAM_MAX_HZ`] on a logarithmic frequency
//! scale using the same Blackman-windowed real FFT and integrated band-power
//! approach as the live [`crate::Analyzer`].

use std::sync::Arc;

use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};

use crate::{SILENCE_DB, blackman, to_db};

pub const SPECTROGRAM_SLICES: usize = 80;
pub const SPECTROGRAM_BANDS: usize = 28;
pub const SPECTROGRAM_MIN_HZ: f32 = 30.0;
pub const SPECTROGRAM_MAX_HZ: f32 = 16_000.0;
pub const SPECTROGRAM_FFT_SIZE: usize = 4_096;

/// Dynamic range mapped into `0..=255` below the adaptive track ceiling.
const DYNAMIC_RANGE_DB: f32 = 60.0;
/// Tracks quieter than this peak dB are treated as silence so noise floors stay dark.
const MIN_CEIL_DB: f32 = -24.0;
const MAX_CEIL_DB: f32 = 0.0;
const SILENCE_THRESHOLD_DB: f32 = -88.0;

/// Compact time × log-frequency spectral graph of a track.
///
/// `cells` is stored in slice-major order: `cells[slice * bands + band]`, where
/// `slice` runs `0..slices` across time and `band` runs `0..bands` from
/// [`SPECTROGRAM_MIN_HZ`] (bottom) to [`SPECTROGRAM_MAX_HZ`] (top).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackSpectrogram {
    pub slices: u16,
    pub bands: u16,
    pub duration_ms: u64,
    pub sample_rate: u32,
    pub cells: Vec<u8>,
}

impl TrackSpectrogram {
    /// Returns the normalized energy `0.0..=1.0` at `(slice, band)`, or `0.0` if out of bounds.
    pub fn value(&self, slice: usize, band: usize) -> f32 {
        let slices = usize::from(self.slices);
        let bands = usize::from(self.bands);
        if slice >= slices || band >= bands {
            return 0.0;
        }
        self.cells
            .get(slice * bands + band)
            .map_or(0.0, |&v| f32::from(v) / 255.0)
    }

    pub fn is_valid(&self) -> bool {
        let expected = usize::from(self.slices).saturating_mul(usize::from(self.bands));
        self.slices > 0 && self.bands > 0 && self.cells.len() == expected
    }
}

/// Lower and upper frequency edges (Hz) for log-spaced band `band` in `0..bands`.
pub fn band_edges_hz(band: usize, bands: usize) -> (f32, f32) {
    debug_assert!(bands > 0 && band < bands);
    let ratio = SPECTROGRAM_MAX_HZ / SPECTROGRAM_MIN_HZ;
    let lo = SPECTROGRAM_MIN_HZ * ratio.powf(band as f32 / bands as f32);
    let hi = SPECTROGRAM_MIN_HZ * ratio.powf((band + 1) as f32 / bands as f32);
    (lo, hi)
}

/// Geometric center frequency (Hz) of band `band` in `0..bands`.
pub fn band_center_hz(band: usize, bands: usize) -> f32 {
    let (lo, hi) = band_edges_hz(band, bands);
    (lo * hi).sqrt()
}

/// Normalized vertical position `0.0..=1.0` (0 = low, 1 = high) for `hz` on the
/// spectrogram's log frequency axis.
pub fn band_position(hz: f32) -> f32 {
    ((hz / SPECTROGRAM_MIN_HZ).log2() / (SPECTROGRAM_MAX_HZ / SPECTROGRAM_MIN_HZ).log2())
        .clamp(0.0, 1.0)
}

/// Index of the band containing `hz`, clamped to `0..bands`.
pub fn band_for_hz(hz: f32, bands: usize) -> usize {
    if bands <= 1 {
        return 0;
    }
    let pos = band_position(hz);
    ((pos * bands as f32).floor() as usize).min(bands - 1)
}

/// Reusable FFT workspace that turns mono PCM slices into a [`TrackSpectrogram`].
pub struct SpectrogramBuilder {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    window_power: f64,
    input: Vec<f32>,
    output: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    power: Vec<f64>,
    cumulative: Vec<f64>,
    bands: usize,
    edges: Vec<(f32, f32)>,
    slices_db: Vec<Vec<f32>>,
}

impl SpectrogramBuilder {
    pub fn new(slices: usize, bands: usize, fft_size: usize) -> Self {
        let slices = slices.max(1);
        let bands = bands.max(1);
        let fft_size = fft_size.next_power_of_two().max(256);
        let mut planner = RealFftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(fft_size);
        let window: Vec<f32> = (0..fft_size).map(|n| blackman(n, fft_size)).collect();
        let window_power = window
            .iter()
            .map(|&w| f64::from(w) * f64::from(w))
            .sum::<f64>()
            / fft_size as f64;
        let edges = (0..bands).map(|b| band_edges_hz(b, bands)).collect();
        Self {
            input: fft.make_input_vec(),
            output: fft.make_output_vec(),
            scratch: fft.make_scratch_vec(),
            power: vec![0.0; fft_size / 2 + 1],
            cumulative: vec![0.0; fft_size / 2 + 2],
            fft,
            window,
            window_power,
            bands,
            edges,
            slices_db: vec![vec![SILENCE_DB; bands]; slices],
        }
    }

    pub fn default_config() -> Self {
        Self::new(SPECTROGRAM_SLICES, SPECTROGRAM_BANDS, SPECTROGRAM_FFT_SIZE)
    }

    pub fn fft_size(&self) -> usize {
        self.window.len()
    }

    pub fn slices(&self) -> usize {
        self.slices_db.len()
    }

    pub fn bands(&self) -> usize {
        self.bands
    }

    /// Computes one slice's band energies (in dBFS) from mono PCM samples and
    /// stores them at `slice_index`. If `mono` is shorter than `fft_size`, it is
    /// zero-padded; if longer, the first `fft_size` samples are analyzed.
    pub fn analyze_slice(&mut self, slice_index: usize, mono: &[f32], sample_rate: u32) {
        if slice_index >= self.slices_db.len() || sample_rate == 0 || mono.is_empty() {
            return;
        }
        let bands = self.compute_band_dbs(mono, sample_rate);
        self.slices_db[slice_index] = bands;
    }

    /// Computes band dBFS values for an arbitrary mono PCM frame without placing
    /// it into a fixed slice index (used when streaming unknown-duration audio).
    pub fn analyze_frame(&mut self, mono: &[f32], sample_rate: u32) -> Vec<f32> {
        if sample_rate == 0 || mono.is_empty() {
            return vec![SILENCE_DB; self.bands];
        }
        self.compute_band_dbs(mono, sample_rate)
    }

    /// Replaces the internal slice matrix by linearly resampling `frames` to the
    /// configured number of slices.
    pub fn set_resampled_frames(&mut self, frames: &[Vec<f32>]) {
        let target_slices = self.slices_db.len();
        if frames.is_empty() {
            for slice in &mut self.slices_db {
                slice.fill(SILENCE_DB);
            }
            return;
        }
        if frames.len() == 1 {
            for slice in &mut self.slices_db {
                slice.copy_from_slice(&frames[0]);
            }
            return;
        }
        let src_last = (frames.len() - 1) as f32;
        let dst_last = target_slices.saturating_sub(1).max(1) as f32;
        for s in 0..target_slices {
            let x = (s as f32 / dst_last) * src_last;
            let lo = (x.floor() as usize).min(frames.len() - 2);
            let frac = x - lo as f32;
            let a = &frames[lo];
            let b = &frames[lo + 1];
            for band in 0..self.bands {
                self.slices_db[s][band] = a[band] + (b[band] - a[band]) * frac;
            }
        }
    }

    /// Fills any silent/unpopulated slices by interpolating from neighboring
    /// populated slices when at least one slice was populated.
    pub fn interpolate_missing_slices(&mut self, populated: &[bool]) {
        if populated.len() != self.slices_db.len() || !populated.iter().any(|&p| p) {
            return;
        }
        let n = self.slices_db.len();
        for s in 0..n {
            if populated[s] {
                continue;
            }
            let left = (0..s).rev().find(|&i| populated[i]);
            let right = ((s + 1)..n).find(|&i| populated[i]);
            match (left, right) {
                (Some(l), Some(r)) => {
                    let frac = (s - l) as f32 / (r - l) as f32;
                    for band in 0..self.bands {
                        let a = self.slices_db[l][band];
                        let b = self.slices_db[r][band];
                        self.slices_db[s][band] = a + (b - a) * frac;
                    }
                }
                (Some(l), None) => {
                    let copy = self.slices_db[l].clone();
                    self.slices_db[s] = copy;
                }
                (None, Some(r)) => {
                    let copy = self.slices_db[r].clone();
                    self.slices_db[s] = copy;
                }
                (None, None) => {}
            }
        }
    }

    /// Normalizes all slices to `0..=255` using a bounded adaptive ceiling and
    /// builds the final [`TrackSpectrogram`].
    pub fn finish(self, duration_ms: u64, sample_rate: u32) -> TrackSpectrogram {
        let slices = self.slices_db.len();
        let bands = self.bands;
        let mut cells = vec![0u8; slices * bands];

        let mut valid_dbs: Vec<f32> = self
            .slices_db
            .iter()
            .flat_map(|row| row.iter().copied())
            .filter(|db| db.is_finite() && *db > SILENCE_THRESHOLD_DB)
            .collect();

        if !valid_dbs.is_empty() {
            valid_dbs.sort_unstable_by(|a, b| a.total_cmp(b));
            // 99th percentile avoids a single transient click squashing the entire graph.
            let p99_idx = ((valid_dbs.len() - 1) as f32 * 0.99).round() as usize;
            let ref_db = valid_dbs[p99_idx];
            if ref_db > SILENCE_THRESHOLD_DB {
                let top_db = ref_db.clamp(MIN_CEIL_DB, MAX_CEIL_DB);
                let bottom_db = top_db - DYNAMIC_RANGE_DB;
                let inv_span = 1.0 / (top_db - bottom_db);
                for (s, row) in self.slices_db.iter().enumerate() {
                    let base = s * bands;
                    for (b, &db) in row.iter().enumerate() {
                        let norm = ((db - bottom_db) * inv_span).clamp(0.0, 1.0);
                        cells[base + b] = (norm * 255.0).round() as u8;
                    }
                }
            }
        }

        TrackSpectrogram {
            slices: slices as u16,
            bands: bands as u16,
            duration_ms,
            sample_rate,
            cells,
        }
    }

    fn compute_band_dbs(&mut self, mono: &[f32], sample_rate: u32) -> Vec<f32> {
        let len = self.window.len();
        let copy_len = mono.len().min(len);
        for i in 0..copy_len {
            let sample = mono[i];
            let clean = if sample.is_finite() { sample } else { 0.0 };
            self.input[i] = clean * self.window[i];
        }
        self.input[copy_len..].fill(0.0);

        if self
            .fft
            .process_with_scratch(&mut self.input, &mut self.output, &mut self.scratch)
            .is_err()
        {
            return vec![SILENCE_DB; self.bands];
        }

        let norm = 1.0 / (len as f64 * len as f64);
        for (slot, bin) in self.power.iter_mut().zip(&self.output) {
            let (re, im) = (f64::from(bin.re), f64::from(bin.im));
            *slot = (re * re + im * im) * norm;
        }
        self.cumulative[0] = 0.0;
        for k in 0..self.power.len() {
            self.cumulative[k + 1] = self.cumulative[k] + self.power[k];
        }

        let bin_hz = f64::from(sample_rate) / len as f64;
        let inv_bin_hz = 1.0 / bin_hz;
        let nyquist = sample_rate as f32 * 0.5;
        let mut out = vec![SILENCE_DB; self.bands];

        for (b, &(lo_hz, hi_hz)) in self.edges.iter().enumerate() {
            if lo_hz >= nyquist {
                continue;
            }
            let hi = hi_hz.min(nyquist);
            if hi <= lo_hz {
                continue;
            }
            let sum = self.integral(f64::from(hi) * inv_bin_hz)
                - self.integral(f64::from(lo_hz) * inv_bin_hz);
            let power = 4.0 * sum.max(0.0) / self.window_power;
            out[b] = to_db(power);
        }
        out
    }

    fn integral(&self, bin: f64) -> f64 {
        let bins = self.power.len();
        let x = (bin + 0.5).clamp(0.0, bins as f64);
        let k = x.floor() as usize;
        if k >= bins {
            return self.cumulative[bins];
        }
        self.cumulative[k] + (x - k as f64) * self.power[k]
    }
}

/// Mixes interleaved multi-channel `f32` audio down to mono, appending into `out`
/// up to `max_frames` total frames in `out`.
pub fn push_mono_frames(
    interleaved: &[f32],
    channels: usize,
    out: &mut Vec<f32>,
    max_frames: usize,
) {
    if channels == 0 || out.len() >= max_frames {
        return;
    }
    let remaining = max_frames - out.len();
    if channels == 1 {
        let take = interleaved.len().min(remaining);
        out.extend_from_slice(&interleaved[..take]);
        return;
    }
    let inv = 1.0 / channels as f32;
    for frame in interleaved.chunks_exact(channels).take(remaining) {
        let sum: f32 = frame.iter().copied().sum();
        out.push(sum * inv);
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;

    use super::*;

    fn sine(hz: f32, sample_rate: u32, len: usize, amplitude: f32) -> Vec<f32> {
        (0..len)
            .map(|n| amplitude * (TAU * hz * n as f32 / sample_rate as f32).sin())
            .collect()
    }

    #[test]
    fn pure_sine_tones_land_in_expected_low_mid_high_bands() {
        let sample_rate = 44_100;
        let test_freqs = [65.0_f32, 1_000.0, 8_000.0];

        for &hz in &test_freqs {
            let mut builder = SpectrogramBuilder::new(4, SPECTROGRAM_BANDS, SPECTROGRAM_FFT_SIZE);
            let wave = sine(hz, sample_rate, SPECTROGRAM_FFT_SIZE, 0.8);
            for s in 0..4 {
                builder.analyze_slice(s, &wave, sample_rate);
            }
            let spec = builder.finish(10_000, sample_rate);
            assert!(spec.is_valid());

            let expected_band = band_for_hz(hz, SPECTROGRAM_BANDS);
            let peak_band = (0..SPECTROGRAM_BANDS)
                .max_by(|&a, &b| spec.value(1, a).total_cmp(&spec.value(1, b)))
                .unwrap();

            assert!(
                peak_band.abs_diff(expected_band) <= 1,
                "sine at {hz} Hz peaked at band {peak_band} (center {:.1} Hz), expected band {expected_band} (center {:.1} Hz)",
                band_center_hz(peak_band, SPECTROGRAM_BANDS),
                band_center_hz(expected_band, SPECTROGRAM_BANDS),
            );
            assert!(
                spec.value(1, peak_band) > 0.9,
                "peak band should normalize near 1.0, got {}",
                spec.value(1, peak_band)
            );

            // Distant bands (> 4 bands away) should have near-zero leakage.
            for b in 0..SPECTROGRAM_BANDS {
                if b.abs_diff(peak_band) > 4 {
                    assert!(
                        spec.value(1, b) < 0.05,
                        "sine at {hz} Hz leaked into distant band {b}: {}",
                        spec.value(1, b)
                    );
                }
            }
        }
    }

    #[test]
    fn silence_produces_all_zero_energy() {
        let mut builder = SpectrogramBuilder::new(8, SPECTROGRAM_BANDS, SPECTROGRAM_FFT_SIZE);
        let zeros = vec![0.0_f32; SPECTROGRAM_FFT_SIZE];
        for s in 0..8 {
            builder.analyze_slice(s, &zeros, 48_000);
        }
        let spec = builder.finish(30_000, 48_000);
        assert!(spec.is_valid());
        assert!(spec.cells.iter().all(|&c| c == 0));
    }

    #[test]
    fn normalization_clamps_values_and_handles_non_finite_samples() {
        let mut builder = SpectrogramBuilder::new(2, SPECTROGRAM_BANDS, SPECTROGRAM_FFT_SIZE);
        let mut loud = sine(440.0, 44_100, SPECTROGRAM_FFT_SIZE, 4.0);
        loud[10] = f32::NAN;
        loud[20] = f32::INFINITY;
        builder.analyze_slice(0, &loud, 44_100);
        builder.analyze_slice(1, &sine(440.0, 44_100, SPECTROGRAM_FFT_SIZE, 0.05), 44_100);

        let spec = builder.finish(5_000, 44_100);
        assert!(spec.is_valid());
        let band = band_for_hz(440.0, SPECTROGRAM_BANDS);
        assert!(spec.value(0, band) <= 1.0);
        assert!(spec.value(0, band) > spec.value(1, band));
    }

    #[test]
    fn quiet_tracks_still_use_visible_dynamic_range_while_very_quiet_noise_stays_dark() {
        let sample_rate = 44_100;
        let quiet_tone = sine(1_000.0, sample_rate, SPECTROGRAM_FFT_SIZE, 0.1); // -20 dBFS
        let mut builder = SpectrogramBuilder::new(2, SPECTROGRAM_BANDS, SPECTROGRAM_FFT_SIZE);
        builder.analyze_slice(0, &quiet_tone, sample_rate);
        builder.analyze_slice(1, &quiet_tone, sample_rate);
        let spec = builder.finish(2_000, sample_rate);
        let band = band_for_hz(1_000.0, SPECTROGRAM_BANDS);
        assert!(spec.value(0, band) > 0.9);

        // -96 dBFS floor must remain zero.
        let floor = sine(1_000.0, sample_rate, SPECTROGRAM_FFT_SIZE, 1e-5);
        let mut b2 = SpectrogramBuilder::new(2, SPECTROGRAM_BANDS, SPECTROGRAM_FFT_SIZE);
        b2.analyze_slice(0, &floor, sample_rate);
        let spec2 = b2.finish(2_000, sample_rate);
        assert!(spec2.cells.iter().all(|&c| c == 0));
    }

    #[test]
    fn time_varying_signal_shifts_across_slices() {
        let sample_rate = 44_100;
        let low = sine(80.0, sample_rate, SPECTROGRAM_FFT_SIZE, 0.7);
        let high = sine(6_000.0, sample_rate, SPECTROGRAM_FFT_SIZE, 0.7);
        let mut builder = SpectrogramBuilder::new(4, SPECTROGRAM_BANDS, SPECTROGRAM_FFT_SIZE);
        builder.analyze_slice(0, &low, sample_rate);
        builder.analyze_slice(1, &low, sample_rate);
        builder.analyze_slice(2, &high, sample_rate);
        builder.analyze_slice(3, &high, sample_rate);
        let spec = builder.finish(8_000, sample_rate);

        let low_band = band_for_hz(80.0, SPECTROGRAM_BANDS);
        let high_band = band_for_hz(6_000.0, SPECTROGRAM_BANDS);
        assert!(spec.value(0, low_band) > 0.8);
        assert!(spec.value(0, high_band) < 0.1);
        assert!(spec.value(3, high_band) > 0.8);
        assert!(spec.value(3, low_band) < 0.1);
    }

    #[test]
    fn interpolation_fills_missing_slices_smoothly() {
        let sample_rate = 44_100;
        let tone = sine(500.0, sample_rate, SPECTROGRAM_FFT_SIZE, 0.8);
        let mut builder = SpectrogramBuilder::new(4, SPECTROGRAM_BANDS, SPECTROGRAM_FFT_SIZE);
        builder.analyze_slice(0, &tone, sample_rate);
        builder.analyze_slice(3, &tone, sample_rate);
        builder.interpolate_missing_slices(&[true, false, false, true]);
        let spec = builder.finish(4_000, sample_rate);
        let band = band_for_hz(500.0, SPECTROGRAM_BANDS);
        assert!(spec.value(1, band) > 0.8);
        assert!(spec.value(2, band) > 0.8);
    }

    #[test]
    fn push_mono_frames_averages_stereo_and_respects_cap() {
        let stereo = [1.0, -1.0, 0.5, 0.5, 0.2, 0.8, 1.0, 1.0];
        let mut out = Vec::new();
        push_mono_frames(&stereo, 2, &mut out, 3);
        assert_eq!(out.len(), 3);
        assert!((out[0] - 0.0).abs() < 1e-6);
        assert!((out[1] - 0.5).abs() < 1e-6);
        assert!((out[2] - 0.5).abs() < 1e-6);
    }
}
