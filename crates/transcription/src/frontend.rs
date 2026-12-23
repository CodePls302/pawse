//! Audio front end for YourMT3+: an anti-aliased resampler to 16 kHz mono and the
//! model's log-magnitude spectrogram.
//!
//! The spectrogram is computed outside the ONNX graph in double precision because
//! the mixture-of-experts router is sensitive to tiny input differences; it matches
//! the export's reference `spectrogram_np` (torchaudio `Spectrogram(n_fft=2048,
//! hop=300, power=1)`, centre reflect padding, DC bin dropped, `ln(x + 1e-5)`,
//! per-segment min-max normalisation with `eps = 0.008`).

use std::sync::Arc;

use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};

/// Sample rate the model consumes.
pub const SAMPLE_RATE: u32 = 16_000;
/// Samples per model segment (~2.048 s).
pub const SEGMENT_SAMPLES: usize = 32_767;
pub const N_FFT: usize = 2048;
pub const HOP: usize = 300;
/// Spectrogram frames per segment.
pub const FRAMES: usize = 1 + SEGMENT_SAMPLES / HOP;
/// Frequency bins per frame (the DC bin is dropped).
pub const BINS: usize = N_FFT / 2;
const PAD: usize = N_FFT / 2;
const LOG_FLOOR: f64 = 1e-5;
const NORM_EPS: f64 = 0.008;

/// Number of model segments for `samples` 16 kHz samples (always at least one).
pub fn segment_count(samples: usize) -> usize {
    samples.div_ceil(SEGMENT_SAMPLES).max(1)
}

/// Start time in seconds of segment `index`.
pub fn segment_start_s(index: usize) -> f64 {
    (index * SEGMENT_SAMPLES) as f64 / f64::from(SAMPLE_RATE)
}

/// Precomputed FFT plan and window for [`SpectrogramPlan::compute`].
#[derive(Clone)]
pub struct SpectrogramPlan {
    fft: Arc<dyn RealToComplex<f64>>,
    window: Vec<f64>,
}

impl Default for SpectrogramPlan {
    fn default() -> Self {
        Self::new()
    }
}

impl SpectrogramPlan {
    pub fn new() -> Self {
        let fft = RealFftPlanner::<f64>::new().plan_fft_forward(N_FFT);
        // Periodic Hann, as torch.hann_window(2048).
        let window = (0..N_FFT)
            .map(|n| 0.5 - 0.5 * (std::f64::consts::TAU * n as f64 / N_FFT as f64).cos())
            .collect();
        Self { fft, window }
    }

    /// `ln(|STFT| + 1e-5)` for one segment, `FRAMES × BINS` row-major, before
    /// normalisation. A segment shorter than [`SEGMENT_SAMPLES`] is zero-padded.
    pub fn log_magnitudes(&self, segment: &[f32]) -> Vec<f64> {
        let mut padded = vec![0.0f64; SEGMENT_SAMPLES + 2 * PAD];
        let x = |i: usize| segment.get(i).map_or(0.0, |&s| f64::from(s));
        let n = SEGMENT_SAMPLES as isize;
        for (j, slot) in padded.iter_mut().enumerate() {
            // numpy "reflect": mirror around the edge samples without repeating them.
            let mut idx = j as isize - PAD as isize;
            if idx < 0 {
                idx = -idx;
            } else if idx >= n {
                idx = 2 * (n - 1) - idx;
            }
            *slot = x(idx as usize);
        }

        let mut frame = self.fft.make_input_vec();
        let mut spectrum: Vec<Complex<f64>> = self.fft.make_output_vec();
        let mut scratch = self.fft.make_scratch_vec();
        let mut out = Vec::with_capacity(FRAMES * BINS);
        for t in 0..FRAMES {
            let start = t * HOP;
            for ((dst, &src), &w) in frame
                .iter_mut()
                .zip(&padded[start..start + N_FFT])
                .zip(&self.window)
            {
                *dst = src * w;
            }
            self.fft
                .process_with_scratch(&mut frame, &mut spectrum, &mut scratch)
                .expect("buffers come from the plan");
            out.extend(
                spectrum[1..=BINS]
                    .iter()
                    .map(|c| (c.norm() + LOG_FLOOR).ln()),
            );
        }
        out
    }

    /// The normalised `[FRAMES, BINS]` spectrogram the encoder takes for one segment.
    pub fn compute(&self, segment: &[f32]) -> Vec<f32> {
        let log = self.log_magnitudes(segment);
        normalise(&log)
    }
}

/// Per-segment min-max normalisation into roughly `[0, 1)`.
fn normalise(log: &[f64]) -> Vec<f32> {
    let (mn, mx) = log
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &v| {
            (lo.min(v), hi.max(v))
        });
    let scale = mx - mn + NORM_EPS;
    log.iter().map(|&v| ((v - mn) / scale) as f32).collect()
}

/// Kernel zero crossings on each side of the centre, in output-rate samples.
const ZERO_CROSSINGS: usize = 48;
/// Kernel table entries per zero crossing (linear interpolation in between).
const TABLE_RESOLUTION: usize = 512;
/// Cutoff as a fraction of the lower Nyquist frequency.
const CUTOFF: f64 = 0.94;
/// Kaiser β for roughly 86 dB of stop-band rejection.
const KAISER_BETA: f64 = 8.6;

fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let half = x / 2.0;
    for k in 1..64 {
        term *= half / k as f64;
        let t2 = term * term;
        sum += t2;
        if t2 < sum * 1e-17 {
            break;
        }
    }
    sum
}

/// Kaiser-windowed sinc sampled from 0 to `ZERO_CROSSINGS` zero crossings.
fn kernel_table() -> Vec<f32> {
    let len = ZERO_CROSSINGS * TABLE_RESOLUTION;
    let norm = bessel_i0(KAISER_BETA);
    (0..=len + 1)
        .map(|i| {
            let u = i as f64 / TABLE_RESOLUTION as f64;
            if u >= ZERO_CROSSINGS as f64 {
                return 0.0;
            }
            let sinc = if i == 0 {
                1.0
            } else {
                let p = std::f64::consts::PI * u;
                p.sin() / p
            };
            let r = u / ZERO_CROSSINGS as f64;
            let window = bessel_i0(KAISER_BETA * (1.0 - r * r).max(0.0).sqrt()) / norm;
            (sinc * window) as f32
        })
        .collect()
}

/// Streaming band-limited (Kaiser-windowed sinc) resampler from any rate to 16 kHz.
///
/// The low-pass sits at 94 % of the lower Nyquist frequency with ~86 dB stop-band
/// rejection, so 44.1 / 48 / 96 kHz material folds no audible aliasing into the
/// 0–8 kHz band the model sees. 16 kHz input passes through untouched.
pub struct Resampler {
    from: u64,
    to: u64,
    /// Cutoff relative to the input Nyquist frequency.
    fc: f64,
    /// Taps each side of the centre, in input samples.
    half_taps: i64,
    table: Vec<f32>,
    buf: Vec<f32>,
    /// Absolute input index of `buf[0]`.
    buf_start: u64,
    received: u64,
    next_out: u64,
}

impl Resampler {
    pub fn new(from: u32) -> Self {
        let from = u64::from(from.max(1));
        let to = u64::from(SAMPLE_RATE);
        let ratio = to as f64 / from as f64;
        let fc = CUTOFF * ratio.min(1.0);
        let half_taps = (ZERO_CROSSINGS as f64 / fc).ceil() as i64 + 1;
        Self {
            from,
            to,
            fc,
            half_taps,
            table: if from == to {
                Vec::new()
            } else {
                kernel_table()
            },
            buf: Vec::new(),
            buf_start: 0,
            received: 0,
            next_out: 0,
        }
    }

    pub fn is_passthrough(&self) -> bool {
        self.from == self.to
    }

    /// Feed input samples; appends every output sample that is now fully determined.
    pub fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if self.is_passthrough() {
            out.extend_from_slice(input);
            self.received += input.len() as u64;
            return;
        }
        self.buf.extend_from_slice(input);
        self.received += input.len() as u64;
        self.emit(false, out);
    }

    /// Flush the tail (the input is treated as zero past its end).
    pub fn finish(&mut self, out: &mut Vec<f32>) {
        if !self.is_passthrough() {
            self.emit(true, out);
        }
    }

    /// Output length for `received` input samples.
    fn total_out(&self) -> u64 {
        (self.received * self.to).div_ceil(self.from)
    }

    fn emit(&mut self, finishing: bool, out: &mut Vec<f32>) {
        let limit = if finishing {
            self.total_out()
        } else {
            u64::MAX
        };
        let step = self.fc * TABLE_RESOLUTION as f64;
        let table_end = (self.table.len() - 2) as f64;
        loop {
            if self.next_out >= limit {
                break;
            }
            let num = self.next_out * self.from;
            let centre = (num / self.to) as i64;
            let frac = (num % self.to) as f64 / self.to as f64;
            let last = centre + self.half_taps;
            if !finishing && last >= self.received as i64 {
                break;
            }
            let first = centre - self.half_taps + 1;
            let mut acc = 0.0f64;
            for k in first..=last {
                let rel = k - self.buf_start as i64;
                if rel < 0 || rel >= self.buf.len() as i64 {
                    continue;
                }
                // Distance from the output instant, in table steps.
                let u = ((k - centre) as f64 - frac).abs() * step;
                if u >= table_end {
                    continue;
                }
                let i = u as usize;
                let t = (u - i as f64) as f32;
                let h = self.table[i] + (self.table[i + 1] - self.table[i]) * t;
                acc += f64::from(self.buf[rel as usize] * h);
            }
            out.push((acc * self.fc) as f32);
            self.next_out += 1;
        }
        // Drop input no future output sample can reach.
        let next_centre = (self.next_out * self.from / self.to) as i64;
        let keep_from = (next_centre - self.half_taps + 1).max(0) as u64;
        if keep_from > self.buf_start {
            let drop = ((keep_from - self.buf_start) as usize).min(self.buf.len());
            self.buf.drain(..drop);
            self.buf_start += drop as u64;
        }
    }
}

/// One-shot resample of a whole mono buffer to 16 kHz.
pub fn resample_to_16k(samples: &[f32], from: u32) -> Vec<f32> {
    if from == SAMPLE_RATE {
        return samples.to_vec();
    }
    let mut resampler = Resampler::new(from);
    let mut out = Vec::with_capacity(
        (samples.len() as u64 * u64::from(SAMPLE_RATE) / u64::from(from.max(1))) as usize + 1,
    );
    resampler.push(samples, &mut out);
    resampler.finish(&mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOLDEN_SPEC: &str = "/tmp/pawse-midi-bench/work/seg/spec.f32";
    const GOLDEN_WAV: &str = "/tmp/pawse-midi-bench/babyslakh/babyslakh_16k/Track00008/mix.wav";
    /// The golden spectrogram is segment 10 of BabySlakh Track00008's mix.
    const GOLDEN_SEGMENT: usize = 10;

    fn tone(rate: u32, hz: f64, seconds: f64) -> Vec<f32> {
        let n = (f64::from(rate) * seconds) as usize;
        (0..n)
            .map(|i| (std::f64::consts::TAU * hz * i as f64 / f64::from(rate)).sin() as f32)
            .collect()
    }

    fn rms(x: &[f32]) -> f64 {
        (x.iter().map(|&v| f64::from(v) * f64::from(v)).sum::<f64>() / x.len() as f64).sqrt()
    }

    /// RMS away from the start/end transients.
    fn steady_rms(x: &[f32]) -> f64 {
        let edge = x.len() / 8;
        rms(&x[edge..x.len() - edge])
    }

    #[test]
    fn sixteen_khz_passes_through_bit_exact() {
        let x = tone(16_000, 440.0, 0.5);
        assert_eq!(resample_to_16k(&x, 16_000), x);
        let mut r = Resampler::new(16_000);
        let mut out = Vec::new();
        r.push(&x[..100], &mut out);
        r.push(&x[100..], &mut out);
        r.finish(&mut out);
        assert_eq!(out, x);
    }

    #[test]
    fn output_length_follows_the_rate_ratio() {
        for (rate, n) in [
            (44_100u32, 44_100usize),
            (48_000, 48_001),
            (96_000, 9_600),
            (8_000, 800),
        ] {
            let out = resample_to_16k(&vec![0.1; n], rate);
            assert_eq!(
                out.len() as u64,
                (n as u64 * 16_000).div_ceil(u64::from(rate)),
                "{rate}"
            );
        }
    }

    #[test]
    fn passband_tones_keep_their_level_and_frequency() {
        for rate in [22_050u32, 44_100, 48_000, 88_200, 96_000, 192_000] {
            for hz in [100.0, 1_000.0, 6_000.0] {
                let out = resample_to_16k(&tone(rate, hz, 1.0), rate);
                let expected = tone(16_000, hz, 1.0);
                let lvl = steady_rms(&out) / std::f64::consts::FRAC_1_SQRT_2;
                assert!(
                    (lvl - 1.0).abs() < 2e-3,
                    "{rate} Hz / {hz} Hz tone level {lvl}"
                );
                let edge = out.len() / 8;
                let err = out[edge..out.len() - edge]
                    .iter()
                    .zip(&expected[edge..])
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0f32, f32::max);
                assert!(err < 3e-3, "{rate} Hz / {hz} Hz: max error {err}");
            }
        }
    }

    #[test]
    fn content_above_8_khz_does_not_alias_into_the_band() {
        for rate in [44_100u32, 48_000, 96_000] {
            for hz in [8_500.0, 12_000.0, 15_000.0, 20_000.0] {
                let out = resample_to_16k(&tone(rate, hz, 1.0), rate);
                let db = 20.0 * (steady_rms(&out) / std::f64::consts::FRAC_1_SQRT_2).log10();
                assert!(
                    db < -75.0,
                    "{rate} Hz input, {hz} Hz tone aliases at {db:.1} dB"
                );
            }
        }
    }

    #[test]
    fn streaming_in_odd_chunks_matches_one_shot() {
        let x: Vec<f32> = (0..30_000)
            .map(|i| ((i * 7919) % 2003) as f32 / 1001.0 - 1.0)
            .collect();
        let whole = resample_to_16k(&x, 44_100);
        let mut r = Resampler::new(44_100);
        let mut out = Vec::new();
        let mut pos = 0;
        for size in [1usize, 7, 333, 4096, 17].iter().cycle() {
            if pos >= x.len() {
                break;
            }
            let end = (pos + size).min(x.len());
            r.push(&x[pos..end], &mut out);
            pos = end;
        }
        r.finish(&mut out);
        assert_eq!(out, whole);
    }

    #[test]
    fn spectrogram_shape_and_range() {
        assert_eq!(FRAMES, 110);
        let plan = SpectrogramPlan::new();
        let spec = plan.compute(&tone(16_000, 440.0, 1.0));
        assert_eq!(spec.len(), FRAMES * BINS);
        let (mn, mx) = spec
            .iter()
            .fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
        assert_eq!(mn, 0.0);
        assert!(mx < 1.0 && mx > 0.99, "max {mx}");
        assert_eq!(segment_count(0), 1);
        assert_eq!(segment_count(SEGMENT_SAMPLES), 1);
        assert_eq!(segment_count(SEGMENT_SAMPLES + 1), 2);
    }

    /// Direct O(N²) DFT of chosen frames of a chirp, with numpy's reflect padding.
    #[test]
    fn log_magnitudes_match_a_direct_dft() {
        let chirp: Vec<f32> = (0..SEGMENT_SAMPLES)
            .map(|i| {
                let t = i as f64 / 16_000.0;
                (0.6 * (std::f64::consts::TAU * (200.0 * t + 900.0 * t * t)).sin()
                    + 0.05 * (std::f64::consts::TAU * 3_000.0 * t).cos()) as f32
            })
            .collect();
        let plan = SpectrogramPlan::new();
        let fast = plan.log_magnitudes(&chirp);
        let reflect = |j: isize| -> f64 {
            let n = SEGMENT_SAMPLES as isize;
            let mut i = j - PAD as isize;
            if i < 0 {
                i = -i;
            } else if i >= n {
                i = 2 * (n - 1) - i;
            }
            f64::from(chirp[i as usize])
        };
        let mut max_diff = 0.0f64;
        for t in [0usize, 1, 54, 108, 109] {
            for k in (1..=BINS).step_by(37) {
                let (mut re, mut im) = (0.0f64, 0.0f64);
                for (n, &w) in plan.window.iter().enumerate() {
                    let x = reflect((t * HOP + n) as isize) * w;
                    let ph = -std::f64::consts::TAU * (k * n) as f64 / N_FFT as f64;
                    re += x * ph.cos();
                    im += x * ph.sin();
                }
                let want = ((re * re + im * im).sqrt() + LOG_FLOOR).ln();
                max_diff = max_diff.max((want - fast[t * BINS + k - 1]).abs());
            }
        }
        assert!(max_diff < 1e-6, "max |diff| {max_diff}");
    }

    fn read_pcm16_wav(path: &str) -> Option<Vec<f32>> {
        let bytes = std::fs::read(path).ok()?;
        let mut pos = 12;
        while pos + 8 <= bytes.len() {
            let id = &bytes[pos..pos + 4];
            let len = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().ok()?) as usize;
            if id == b"data" {
                let data = &bytes[pos + 8..(pos + 8 + len).min(bytes.len())];
                return Some(
                    data.as_chunks::<2>()
                        .0
                        .iter()
                        .map(|&c| f32::from(i16::from_le_bytes(c)) / 32_768.0)
                        .collect(),
                );
            }
            pos += 8 + len + (len & 1);
        }
        None
    }

    /// Matches the reference implementation's dump for a real segment, if present.
    #[test]
    fn matches_the_golden_reference_spectrogram() {
        let (Ok(golden), Some(audio)) = (std::fs::read(GOLDEN_SPEC), read_pcm16_wav(GOLDEN_WAV))
        else {
            eprintln!("skipping: {GOLDEN_SPEC} / {GOLDEN_WAV} not present");
            return;
        };
        let golden: Vec<f32> = golden
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&c| f32::from_le_bytes(c))
            .collect();
        let start = GOLDEN_SEGMENT * SEGMENT_SAMPLES;
        let segment = &audio[start..(start + SEGMENT_SAMPLES).min(audio.len())];
        let ours = SpectrogramPlan::new().compute(segment);
        assert_eq!(ours.len(), golden.len());
        let max_diff = ours
            .iter()
            .zip(&golden)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(max_diff < 1e-5, "max |diff| vs reference {max_diff:e}");
    }
}
