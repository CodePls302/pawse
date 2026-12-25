//! What the parts of the app that make sound agree on, without any of them: the output a
//! player writes to, its fades and volume curve, the tap the spectrum listens on, and why a
//! signal is not bit-perfect. `audio_output` drives a sound card with it and `cast` an AirPlay
//! speaker; the Android app takes this and leaves cpal behind.

mod bit_perfect;
mod fade;
mod tap;

pub use bit_perfect::{BitPerfectIssue, BitPerfectStatus, UNITY_VOLUME_TOLERANCE};
pub use fade::{FadeEvent, FadeState, apply_fade_gain, calculate_volume_scaled};
pub use tap::SignalTap;

use audio_common::AudioBatch;

pub trait AudioOutput: Send + Sync {
    fn write(&self, samples: &AudioBatch) -> usize;
    fn clear(&self);
    fn pause(&self);
    fn resume(&self);
    fn is_playing(&self) -> bool;
    fn set_volume(&self, volume: f32);
}

pub trait EngineOutput: AudioOutput {
    fn begin_fade(&self, start: Option<f32>, target: f32, duration_ms: u32);
    fn take_fade_event(&self) -> Option<FadeEvent>;
    fn reset_fade(&self);
    fn release_paused(&self);
    fn set_equalized(&self, _equalized: bool) {}
    fn set_normalized(&self, _normalized: bool) {}
}
