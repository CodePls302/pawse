//! One track, decoded to the only shape the output side deals with: interleaved stereo
//! `f32` at a rate Android's mixer accepts.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;

use audio_common::{AudioBatch, AudioError, AudioSource, ReplayGain};
use audio_decoder::Decoder;
use dsd::HalfbandDecimator;

use crate::relay::Failure;

/// `AudioTrack` takes no more than this; DSD and 352.8/384 kHz PCM are halved down to it.
const MAX_RATE: u32 = 192_000;
const HALFBAND_TAPS: usize = 31;
/// Cap on what a seek may drop to land exactly, so a decoder that reports a landing
/// point far off cannot stall playback.
const MAX_SKIP_SECONDS: u64 = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackFile {
    pub path: PathBuf,
    pub start_ms: u64,
    pub duration_ms: Option<u64>,
}

impl TrackFile {
    /// One track of a cue sheet rather than a file of its own.
    pub fn is_slice(&self) -> bool {
        self.start_ms > 0 || self.duration_ms.is_some()
    }
}

/// What the file holds, for the line under the title.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SourceFormat {
    pub sample_rate: u32,
    pub bit_depth: u8,
    pub dsd_rate: Option<u32>,
    pub lossy: bool,
    /// More than two channels, which are folded into two.
    pub folded: bool,
}

impl std::fmt::Display for SourceFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(rate) = self.dsd_rate {
            return write!(f, "DSD{}", (f64::from(rate) / 44_100.0).round());
        }
        if self.sample_rate == 0 {
            return Ok(());
        }
        write!(f, "{} kHz", f64::from(self.sample_rate) / 1000.0)?;
        if !self.lossy && self.bit_depth > 0 {
            write!(f, " · {}-bit", self.bit_depth)?;
        }
        Ok(())
    }
}

/// What comes next of a track that may not be there yet.
#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    Block,
    End,
    /// Nothing right now.
    Wait,
    Broken(Failure),
}

pub struct Stream {
    decoder: Decoder,
    primed: Option<AudioBatch>,
    halvers: Vec<[HalfbandDecimator; 2]>,
    rate: u32,
    format: SourceFormat,
    /// Output frames still to drop after a seek that landed early.
    skip: u64,
    /// Output frames left before a cue track ends inside its file.
    left: Option<u64>,
    /// Output frames until the end of the track as far as the file says, for a crossfade.
    remaining: Option<u64>,
    samples: Vec<f32>,
    planar: [Vec<f32>; 2],
    halved: [Vec<f32>; 2],
}

/// Malformed files make third-party decoders panic; that must cost one track, not the app.
fn guard<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(work))
        .unwrap_or_else(|_| Err("the decoder crashed on this file".to_string()))
}

impl Stream {
    pub fn open(file: &TrackFile, at_ms: u64) -> Result<Self, String> {
        Self::from_decoder(|| Decoder::open(&file.path), file, at_ms)
            .map_err(|error| format!("{}: {error}", file.path.display()))
    }

    /// `file` says which part of what `open` returns is the track.
    pub fn from_decoder(
        open: impl FnOnce() -> Result<Decoder, AudioError>,
        file: &TrackFile,
        at_ms: u64,
    ) -> Result<Self, String> {
        guard(|| Self::prepared(open().map_err(|e| e.to_string())?, file, at_ms))
    }

    fn prepared(mut decoder: Decoder, file: &TrackFile, at_ms: u64) -> Result<Self, String> {
        let params = decoder.params();
        let whole_ms = decoder.duration().map(|d| d.as_millis() as u64);

        let target_ms = file.start_ms + at_ms;
        let landed_ms = if target_ms > 0 {
            seek(&mut decoder, target_ms, params.sample_rate)?
        } else {
            0.0
        };

        let primed = loop {
            match decoder.next_buffer().map_err(|e| e.to_string())? {
                Some(batch) if batch.data.is_empty() => {}
                batch => break batch,
            }
        };
        // The container can announce another rate than the codec delivers.
        let source_rate = primed
            .as_ref()
            .map_or(params.sample_rate, |batch| batch.metadata.sample_rate);
        if source_rate == 0 {
            return Err("no sample rate".to_string());
        }
        let mut rate = source_rate;
        let mut halvers = Vec::new();
        while rate > MAX_RATE {
            rate /= 2;
            halvers.push([(); 2].map(|()| HalfbandDecimator::new(HALFBAND_TAPS)));
        }

        let frames = |ms: f64| (ms.max(0.0) * f64::from(rate) / 1000.0).round() as u64;
        let end_ms = file.duration_ms.map(|length| file.start_ms + length);
        let left = match (end_ms, whole_ms) {
            (Some(end), Some(whole)) if end < whole => {
                Some(frames(end.saturating_sub(target_ms) as f64))
            }
            _ => None,
        };
        Ok(Self {
            decoder,
            primed,
            halvers,
            rate,
            format: SourceFormat {
                sample_rate: source_rate,
                bit_depth: params.bit_depth,
                dsd_rate: params.dsd_rate,
                lossy: false,
                folded: params.channels.to_u8() > 2,
            },
            skip: frames(target_ms as f64 - landed_ms).min(MAX_SKIP_SECONDS * u64::from(rate)),
            left,
            remaining: left
                .or_else(|| whole_ms.map(|whole| frames(whole.saturating_sub(target_ms) as f64))),
            samples: Vec::new(),
            planar: Default::default(),
            halved: Default::default(),
        }
        .classified())
    }

    fn classified(mut self) -> Self {
        use audio_decoder::Codec;
        self.format.lossy = matches!(
            self.decoder.codec(),
            Codec::Mp3 | Codec::Aac | Codec::Vorbis | Codec::Opus
        );
        self
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn format(&self) -> SourceFormat {
        self.format
    }

    /// Frames left to decode. `None` if the file does not say how long it is.
    pub fn remaining(&self) -> Option<u64> {
        self.remaining
    }

    pub fn replay_gain(&self) -> Option<ReplayGain> {
        self.decoder.replay_gain()
    }

    /// Replace `out` with the next stretch of stereo samples. `false` means the track is over.
    pub fn next(&mut self, out: &mut Vec<f32>) -> Result<bool, String> {
        guard(|| self.next_unguarded(out))
    }

    fn next_unguarded(&mut self, out: &mut Vec<f32>) -> Result<bool, String> {
        out.clear();
        while out.is_empty() {
            if self.left == Some(0) {
                return Ok(false);
            }
            let batch = match self.primed.take() {
                Some(batch) => Some(batch),
                None => self.decoder.next_buffer().map_err(|e| e.to_string())?,
            };
            let Some(batch) = batch else {
                return Ok(false);
            };
            batch.data.to_f32_into(&mut self.samples);
            to_stereo(
                &self.samples,
                usize::from(batch.metadata.channels.to_u8()),
                out,
            );
            if !self.halvers.is_empty() {
                self.halve(out);
            }
            self.trim(out);
        }
        if let Some(remaining) = &mut self.remaining {
            *remaining = remaining.saturating_sub(out.len() as u64 / 2);
        }
        Ok(true)
    }

    fn halve(&mut self, out: &mut Vec<f32>) {
        for (channel, plane) in self.planar.iter_mut().enumerate() {
            plane.clear();
            plane.extend(out.iter().skip(channel).step_by(2));
        }
        for stage in &mut self.halvers {
            for (channel, halver) in stage.iter_mut().enumerate() {
                self.halved[channel].clear();
                halver.process(&self.planar[channel], &mut self.halved[channel]);
            }
            std::mem::swap(&mut self.planar, &mut self.halved);
        }
        out.clear();
        for (left, right) in self.planar[0].iter().zip(&self.planar[1]) {
            out.extend([*left, *right]);
        }
    }

    fn trim(&mut self, out: &mut Vec<f32>) {
        let drop = self.skip.min(out.len() as u64 / 2);
        if drop > 0 {
            out.drain(..drop as usize * 2);
            self.skip -= drop;
        }
        if let Some(left) = &mut self.left {
            let keep = (*left).min(out.len() as u64 / 2);
            out.truncate(keep as usize * 2);
            *left -= keep;
        }
    }
}

/// Seek to `target_ms` and return where the decoder really landed.
fn seek(decoder: &mut Decoder, target_ms: u64, rate: u32) -> Result<f64, String> {
    if let Some(total) = decoder.exact_frames() {
        let frame = (target_ms * u64::from(rate) / 1000).min(total.saturating_sub(1));
        let landed = decoder.seek_frame(frame).map_err(|e| e.to_string())?;
        return Ok(landed as f64 * 1000.0 / f64::from(rate.max(1)));
    }
    let Some(whole) = decoder.duration().filter(|whole| !whole.is_zero()) else {
        return Ok(target_ms as f64);
    };
    let fraction = target_ms as f64 / 1000.0 / whole.as_secs_f64();
    decoder
        .seek(fraction.clamp(0.0, 1.0) as f32)
        .map(|landed| landed.as_secs_f64() * 1000.0)
        .map_err(|e| e.to_string())
}

/// Fold any channel layout into left and right. Orders follow WAV/FLAC: L R C LFE, then
/// the surrounds in left/right pairs. The low-frequency channel is dropped, as is usual.
fn to_stereo(samples: &[f32], channels: usize, out: &mut Vec<f32>) {
    const SIDE: f32 = std::f32::consts::FRAC_1_SQRT_2;
    match channels {
        0 => {}
        1 => out.extend(samples.iter().flat_map(|&sample| [sample, sample])),
        2 => out.extend_from_slice(samples),
        _ => {
            let (center, surrounds) = match channels {
                3 => (Some(2), 3),
                4 => (None, 2),
                5 => (Some(2), 3),
                _ => (Some(2), 4),
            };
            let pairs = (channels - surrounds) / 2;
            let scale =
                1.0 / (1.0 + SIDE * (pairs as f32 + if center.is_some() { 1.0 } else { 0.0 }));
            for frame in samples.chunks_exact(channels) {
                let middle = center.map_or(0.0, |index| frame[index] * SIDE);
                let mut sides = [frame[0] + middle, frame[1] + middle];
                for pair in frame[surrounds..].as_chunks::<2>().0 {
                    sides[0] += pair[0] * SIDE;
                    sides[1] += pair[1] * SIDE;
                }
                out.extend(sides.map(|side| side * scale));
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use rstest::rstest;
    use std::path::Path;

    /// A 16-bit stereo WAV whose left channel counts up from `first` and whose right
    /// channel is half of it, so any lost or repeated frame shows.
    pub(crate) fn write_ramp(path: &Path, rate: u32, first: i16, frames: usize) {
        write_wav(path, rate, frames, |i| first.wrapping_add(i as i16));
    }

    pub(crate) fn write_wav(path: &Path, rate: u32, frames: usize, at: impl Fn(usize) -> i16) {
        let mut data = Vec::with_capacity(44 + frames * 4);
        let bytes = (frames * 4) as u32;
        data.extend(b"RIFF");
        data.extend((36 + bytes).to_le_bytes());
        data.extend(b"WAVEfmt ");
        data.extend(16u32.to_le_bytes());
        data.extend(1u16.to_le_bytes());
        data.extend(2u16.to_le_bytes());
        data.extend(rate.to_le_bytes());
        data.extend((rate * 4).to_le_bytes());
        data.extend(4u16.to_le_bytes());
        data.extend(16u16.to_le_bytes());
        data.extend(b"data");
        data.extend(bytes.to_le_bytes());
        for i in 0..frames {
            let value = at(i);
            data.extend(value.to_le_bytes());
            data.extend((value / 2).to_le_bytes());
        }
        std::fs::write(path, data).unwrap();
    }

    pub(crate) fn scratch_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pawse_android_{name}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn left_channel(stream: &mut Stream) -> Vec<i32> {
        let (mut block, mut all) = (Vec::new(), Vec::new());
        while stream.next(&mut block).unwrap() {
            all.extend(block.iter().step_by(2).map(|s| (s * 32768.0) as i32));
        }
        all
    }

    #[test]
    fn a_slice_of_a_file_starts_and_ends_on_the_exact_frame() {
        let path = scratch_dir("slice").join("ramp.wav");
        write_ramp(&path, 48_000, 0, 24_000);
        let slice = TrackFile {
            path,
            start_ms: 100,
            duration_ms: Some(50),
        };
        let expected: Vec<i32> = (4_800..7_200).collect();
        assert_eq!(
            left_channel(&mut Stream::open(&slice, 0).unwrap()),
            expected
        );
        assert_eq!(
            left_channel(&mut Stream::open(&slice, 20).unwrap()),
            expected[960..]
        );
    }

    #[test]
    fn rates_above_the_mixer_limit_are_halved() {
        let path = scratch_dir("rate").join("fast.wav");
        write_ramp(&path, 352_800, 0, 8_000);
        let file = TrackFile {
            path,
            start_ms: 0,
            duration_ms: None,
        };
        let mut stream = Stream::open(&file, 0).unwrap();
        assert_eq!(stream.rate(), 176_400);
        assert_eq!(stream.format().sample_rate, 352_800);
        assert_eq!(left_channel(&mut stream).len(), 4_000);
    }

    #[rstest]
    #[case(44_100, 16, None, false, "44.1 kHz · 16-bit")]
    #[case(48_000, 16, None, true, "48 kHz")]
    #[case(352_800, 24, Some(2_822_400), false, "DSD64")]
    #[case(0, 0, None, false, "")]
    fn describes_the_source(
        #[case] sample_rate: u32,
        #[case] bit_depth: u8,
        #[case] dsd_rate: Option<u32>,
        #[case] lossy: bool,
        #[case] line: &str,
    ) {
        let format = SourceFormat {
            sample_rate,
            bit_depth,
            dsd_rate,
            lossy,
            folded: false,
        };
        assert_eq!(format.to_string(), line);
    }

    #[test]
    fn an_unreadable_file_names_itself() {
        let file = TrackFile {
            path: PathBuf::from("/nowhere/lost.flac"),
            start_ms: 0,
            duration_ms: None,
        };
        let error = Stream::open(&file, 0).err().unwrap();
        assert!(error.starts_with("/nowhere/lost.flac"));
    }

    #[rstest]
    #[case::mono(1, &[0.5], [0.5, 0.5])]
    #[case::stereo(2, &[0.25, -0.5], [0.25, -0.5])]
    #[case::full_scale_surround(6, &[1.0, 1.0, 1.0, 1.0, 1.0, 1.0], [1.0, 1.0])]
    #[case::lfe_is_dropped(6, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0], [0.0, 0.0])]
    fn folds_to_stereo(#[case] channels: usize, #[case] frame: &[f32], #[case] want: [f32; 2]) {
        let mut out = Vec::new();
        to_stereo(frame, channels, &mut out);
        assert!((out[0] - want[0]).abs() < 1e-6 && (out[1] - want[1]).abs() < 1e-6);
    }

    /// Not a check but a measurement, for choosing the Android profile's `opt-level`:
    /// `PAWSE_DECODE=/sdcard/Music/x.flac:/sdcard/Music/y.opus <test binary> --ignored --nocapture`
    #[test]
    #[ignore = "needs PAWSE_DECODE"]
    fn decode_speed() {
        for path in std::env::var("PAWSE_DECODE").unwrap().split(':') {
            let file = TrackFile {
                path: path.into(),
                start_ms: 0,
                duration_ms: None,
            };
            let (mut frames, mut peak, mut rate) = (0, 0.0_f32, 0);
            let mut best = f64::MAX;
            for _ in 0..3 {
                let start = std::time::Instant::now();
                let mut stream = Stream::open(&file, 0).unwrap();
                rate = stream.rate();
                frames = 0;
                let mut out = Vec::new();
                while stream.next(&mut out).unwrap() {
                    frames += out.len() / 2;
                    peak = out.iter().fold(peak, |peak, sample| peak.max(sample.abs()));
                    out.clear();
                }
                best = best.min(start.elapsed().as_secs_f64());
            }
            let seconds = frames as f64 / f64::from(rate);
            println!(
                "{:7.0}x realtime, {rate} Hz, peak {peak:.3}, {path}",
                seconds / best
            );
        }
    }
}
