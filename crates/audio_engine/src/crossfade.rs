//! Crossfade between two tracks: the gain curve, how long a fade may be, the
//! frame-by-frame mix, and the outgoing track that keeps decoding under the
//! incoming one. The loop wiring (when to arm, start and drop) is in `engine.rs`.

use std::f32::consts::FRAC_PI_2;
use std::time::Duration;

use audio_common::{AudioBatch, StreamParams};
use loudness::GainStage;

use crate::TrackLoudness;
use crate::stream::{Poll, Source};

/// Shorter fades are not worth a mix: the hand-over stays gapless.
pub const MIN_FADE: Duration = Duration::from_millis(500);

/// A fade never takes more than this share of either track, so a short track
/// is not mostly fade and the outgoing one has always been heard past half.
const MAX_SHARE_DIVISOR: u32 = 3;

/// Equal-power gains `(outgoing, incoming)` at `progress` in `0..=1`: the sum of
/// their squares is 1, so two uncorrelated tracks keep their loudness through
/// the fade instead of dipping in the middle as a linear fade does.
pub fn gains(progress: f32) -> (f32, f32) {
    let angle = progress.clamp(0.0, 1.0) * FRAC_PI_2;
    (angle.cos(), angle.sin())
}

/// The fade to use for a `requested` length between tracks of the given
/// lengths: at most a third of the shorter one, and `None` when that leaves
/// less than `MIN_FADE`.
pub fn fade_length(
    requested: Duration,
    outgoing: Duration,
    incoming: Duration,
) -> Option<Duration> {
    let limit = outgoing.min(incoming) / MAX_SHARE_DIVISOR;
    let fade = requested.min(limit);
    (fade >= MIN_FADE).then_some(fade)
}

/// Whether two sources can be mixed without a stream rebuild in the middle of
/// the fade: same rate, channels and bit depth (the output rebuilds its stream
/// on any of them), and neither decoded from DSD.
pub fn can_mix(outgoing: &StreamParams, incoming: &StreamParams) -> bool {
    outgoing.sample_rate == incoming.sample_rate
        && outgoing.channels == incoming.channels
        && outgoing.bit_depth == incoming.bit_depth
        && outgoing.dsd_rate.is_none()
        && incoming.dsd_rate.is_none()
}

/// The position of a running fade, in frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ramp {
    total: u64,
    done: u64,
}

impl Ramp {
    pub fn new(length: Duration, sample_rate: u32) -> Self {
        let total = (length.as_secs_f64() * f64::from(sample_rate)).round() as u64;
        Self {
            total: total.max(1),
            done: 0,
        }
    }

    pub fn is_done(&self) -> bool {
        self.done >= self.total
    }

    /// Mixes `outgoing` into `incoming` (both interleaved f32 with `channels`
    /// channels) frame by frame along the curve, and returns how many outgoing
    /// samples it used. Frames past the end of the fade keep the incoming at
    /// unity and use no outgoing samples; frames past the end of `outgoing`
    /// (it ended early or has nothing decoded yet) get the incoming's gain only.
    pub fn mix(&mut self, incoming: &mut [f32], outgoing: &[f32], channels: usize) -> usize {
        let channels = channels.max(1);
        let mut used = 0;
        for (index, frame) in incoming.chunks_exact_mut(channels).enumerate() {
            if self.is_done() {
                break;
            }
            let (out_gain, in_gain) = gains(self.done as f32 / self.total as f32);
            let start = index * channels;
            let tail = outgoing.get(start..start + channels);
            for (channel, sample) in frame.iter_mut().enumerate() {
                let old = tail.map_or(0.0, |tail| tail[channel]);
                *sample = *sample * in_gain + old * out_gain;
            }
            if tail.is_some() {
                used = start + channels;
            }
            self.done += 1;
        }
        used
    }
}

/// The next track, opened and checked ahead of the fade (`Command::ArmCrossfade`).
pub(crate) struct Armed {
    pub id: i64,
    pub source: Source,
    pub start_offset: Option<Duration>,
    pub track_duration: Option<Duration>,
    pub loudness: TrackLoudness,
    pub fade: Duration,
}

/// The track fading out: its own source, normalization gain and cue end, and
/// what it has decoded that the mix has not taken yet.
pub(crate) struct Outgoing {
    source: Source,
    normalizer: GainStage,
    position: Duration,
    track_end: Option<Duration>,
    pending: Vec<f32>,
    finished: bool,
}

impl Outgoing {
    pub fn new(
        source: Source,
        normalizer: GainStage,
        position: Duration,
        track_end: Option<Duration>,
    ) -> Self {
        Self {
            source,
            normalizer,
            position,
            track_end,
            pending: Vec::new(),
            finished: false,
        }
    }

    /// Decodes until `samples` samples are waiting or the track is over. A
    /// stream with nothing buffered yet leaves the gap for this batch: the
    /// engine thread never waits on it.
    fn fill(&mut self, samples: usize) {
        while self.pending.len() < samples && !self.finished {
            match self.source.poll() {
                Poll::Ready(mut batch) => {
                    if trim_to(self.track_end, self.position, &mut batch) {
                        self.finished = true;
                        break;
                    }
                    let channels = batch.metadata.channels.to_u8() as usize;
                    let frames = batch.data.len() / channels.max(1);
                    self.position += Duration::from_secs_f64(
                        frames as f64 / f64::from(batch.metadata.sample_rate),
                    );
                    self.normalizer.process(&mut batch.data, channels);
                    self.pending.extend_from_slice(batch.data.f32_mut());
                }
                Poll::Pending => break,
                Poll::Ended | Poll::Failed(_) => self.finished = true,
            }
        }
    }
}

/// A running crossfade: the outgoing track and how far the fade has gone.
pub(crate) struct Mixing {
    pub outgoing: Outgoing,
    pub ramp: Ramp,
}

impl Mixing {
    /// Mixes the outgoing track under `incoming` (converted to f32 in place).
    /// Returns `true` once the fade is over and the outgoing track can go.
    pub fn mix(&mut self, incoming: &mut AudioBatch) -> bool {
        let channels = incoming.metadata.channels.to_u8() as usize;
        let samples = incoming.data.f32_mut();
        self.outgoing.fill(samples.len());
        let used = self.ramp.mix(samples, &self.outgoing.pending, channels);
        self.outgoing.pending.drain(..used);
        self.ramp.is_done()
    }
}

/// Cuts `batch` at `track_end`; `true` when nothing of it is left (the track is
/// over).
pub(crate) fn trim_to(
    track_end: Option<Duration>,
    position: Duration,
    batch: &mut AudioBatch,
) -> bool {
    let Some(track_end) = track_end else {
        return false;
    };
    let frames = frames_until(track_end, position, batch.metadata.sample_rate);
    if frames == 0 {
        return true;
    }
    let channels = batch.metadata.channels.to_u8() as usize;
    batch.data.truncate(frames * channels);
    false
}

pub(crate) fn frames_until(track_end: Duration, position: Duration, sample_rate: u32) -> usize {
    let remaining = track_end.saturating_sub(position);
    (remaining.as_secs_f64() * sample_rate as f64).round() as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use audio_common::ChannelCount;

    fn secs(s: f32) -> Duration {
        Duration::from_secs_f32(s)
    }

    #[test]
    fn equal_power_keeps_the_power_and_ends_on_the_new_track() {
        assert_eq!(gains(0.0), (1.0, 0.0));
        let (out, inc) = gains(1.0);
        assert!(out.abs() < 1e-6 && (inc - 1.0).abs() < 1e-6);
        for step in 0..=20 {
            let (out, inc) = gains(step as f32 / 20.0);
            assert!((out * out + inc * inc - 1.0).abs() < 1e-5);
        }
        let (out, inc) = gains(0.5);
        assert!((out - inc).abs() < 1e-6, "the midpoint is symmetric");
        assert!(out > 0.7, "no linear dip: {out}");
        assert_eq!(gains(-1.0), gains(0.0));
        assert_eq!(gains(2.0), gains(1.0));
    }

    #[test]
    fn a_fade_is_clamped_to_a_third_of_the_shorter_track() {
        let long = secs(240.0);
        assert_eq!(fade_length(secs(6.0), long, long), Some(secs(6.0)));
        assert_eq!(fade_length(secs(12.0), secs(30.0), long), Some(secs(10.0)));
        assert_eq!(fade_length(secs(12.0), long, secs(9.0)), Some(secs(3.0)));
        assert_eq!(fade_length(secs(6.0), long, secs(1.2)), None);
        assert_eq!(fade_length(Duration::ZERO, long, long), None);
    }

    fn params(rate: u32, channels: u8, bits: u8) -> StreamParams {
        StreamParams::new(rate, ChannelCount::from_u8(channels), bits)
    }

    #[test]
    fn only_the_same_format_is_mixed() {
        let cd = params(44_100, 2, 16);
        assert!(can_mix(&cd, &cd));
        assert!(!can_mix(&cd, &params(48_000, 2, 16)));
        assert!(!can_mix(&cd, &params(44_100, 1, 16)));
        assert!(!can_mix(&cd, &params(44_100, 2, 24)));
        assert!(!can_mix(&cd, &cd.with_dsd_rate(2_822_400)));
    }

    #[test]
    fn the_mix_follows_the_curve_and_counts_what_it_used() {
        let mut ramp = Ramp { total: 4, done: 0 };
        let mut incoming = vec![1.0; 4];
        let outgoing = vec![1.0; 4];
        assert_eq!(ramp.mix(&mut incoming, &outgoing, 2), 4);
        let (o0, i0) = gains(0.0);
        let (o1, i1) = gains(0.25);
        assert_eq!(incoming, vec![o0 + i0, o0 + i0, o1 + i1, o1 + i1]);
        assert!(!ramp.is_done());
    }

    #[test]
    fn an_outgoing_track_that_runs_out_leaves_the_incoming_fading_in() {
        let mut ramp = Ramp { total: 8, done: 0 };
        let mut incoming = vec![1.0; 6];
        let outgoing = vec![0.5; 2];
        assert_eq!(ramp.mix(&mut incoming, &outgoing, 1), 2);
        for (frame, &sample) in incoming.iter().enumerate().skip(2) {
            let (_, inc) = gains(frame as f32 / 8.0);
            assert_eq!(sample, inc);
        }
    }

    #[test]
    fn frames_past_the_fade_are_untouched_and_use_nothing() {
        let mut ramp = Ramp { total: 2, done: 0 };
        let mut incoming = vec![0.25; 5];
        let outgoing = vec![1.0; 5];
        assert_eq!(ramp.mix(&mut incoming, &outgoing, 1), 2);
        assert!(ramp.is_done());
        assert_eq!(&incoming[2..], &[0.25, 0.25, 0.25]);
        let mut later = vec![0.5; 3];
        assert_eq!(ramp.mix(&mut later, &outgoing, 1), 0);
        assert_eq!(later, vec![0.5; 3]);
    }

    #[test]
    fn a_fade_split_over_batches_matches_one_pass() {
        let mut whole = Ramp::new(Duration::from_millis(10), 1000);
        let mut split = whole;
        let mut one = vec![1.0; 12];
        whole.mix(&mut one, &[0.5; 12], 1);
        let mut parts = vec![1.0; 12];
        let (a, b) = parts.split_at_mut(5);
        let used = split.mix(a, &[0.5; 12], 1);
        split.mix(b, &[0.5; 12][used..], 1);
        assert_eq!(one, parts);
    }

    #[test]
    fn frames_until_counts_whole_frames_to_the_end() {
        let end = Duration::from_secs(10);
        assert_eq!(frames_until(end, Duration::from_secs(9), 44100), 44100);
        assert_eq!(frames_until(end, end, 44100), 0);
        assert_eq!(frames_until(end, Duration::from_secs(11), 44100), 0);
        assert_eq!(
            frames_until(end, end - Duration::from_nanos(5_000), 44100),
            0
        );
    }
}
