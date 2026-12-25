//! Crossfade between two tracks: the outgoing one, which keeps decoding under the
//! incoming one. The curve and the mix are `audio_common::crossfade`. The loop wiring (when to arm, start and drop) is in `engine.rs`.

use std::time::Duration;

use audio_common::AudioBatch;
pub use audio_common::crossfade::{MIN_FADE, Ramp, can_mix, fade_length};
use loudness::GainStage;

use crate::TrackLoudness;
use crate::stream::{Poll, Source};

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
