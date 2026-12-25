use std::sync::atomic::{AtomicU8, Ordering};

use atomic_float::AtomicF32;

/// Signal posted by the real-time callback when a fade ramp reaches its target.
/// Drained by the engine via `Output::take_fade_event`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FadeEvent {
    FadedIn,
    FadedOut,
}

/// Lock-free fade envelope shared between the control side (`begin_fade`) and
/// the real-time callback. The callback ramps `gain` toward `target` by `step`
/// (once per frame) and posts an `event` when it lands on the target.
pub struct FadeState {
    gain: AtomicF32,
    step: AtomicF32,
    target: AtomicF32,
    event: AtomicU8,
}

impl Default for FadeState {
    fn default() -> Self {
        Self::new()
    }
}

impl FadeState {
    pub fn new() -> Self {
        Self {
            gain: AtomicF32::new(1.0),
            step: AtomicF32::new(0.0),
            target: AtomicF32::new(1.0),
            event: AtomicU8::new(0),
        }
    }

    /// Starts a ramp toward `target` over `duration_ms`. If `start` is given,
    /// the gain jumps there first (used to fade in from silence on resume).
    pub fn begin(&self, sample_rate: u32, start: Option<f32>, target: f32, duration_ms: u32) {
        if let Some(s) = start {
            self.gain.store(s, Ordering::SeqCst);
        }
        let from = self.gain.load(Ordering::SeqCst);
        let frames = sample_rate as f32 * (duration_ms as f32 / 1000.0);
        let mag = if frames >= 1.0 { 1.0 / frames } else { 1.0 };
        let step = if target >= from { mag } else { -mag };
        self.target.store(target, Ordering::SeqCst);
        self.event.store(0, Ordering::SeqCst);
        // Store step last so the callback never sees a stale target/gain.
        self.step.store(step, Ordering::SeqCst);
    }

    pub fn take_event(&self) -> Option<FadeEvent> {
        match self.event.swap(0, Ordering::SeqCst) {
            1 => Some(FadeEvent::FadedIn),
            2 => Some(FadeEvent::FadedOut),
            _ => None,
        }
    }

    /// Cancels any ramp and pins the gain at unity. Used when (re)loading or
    /// stopping a track so fresh content never inherits a stale/frozen gain.
    pub fn reset(&self) {
        self.step.store(0.0, Ordering::SeqCst);
        self.target.store(1.0, Ordering::SeqCst);
        self.gain.store(1.0, Ordering::SeqCst);
        self.event.store(0, Ordering::SeqCst);
    }

    /// A completed fade-out (gain pinned at 0 with no active ramp) means the
    /// callback should emit silence WITHOUT draining the ring buffer, so the
    /// un-played samples survive for a seamless fade-in on resume.
    pub fn is_frozen(&self) -> bool {
        self.gain.load(Ordering::Relaxed) == 0.0 && self.step.load(Ordering::Relaxed) == 0.0
    }
}

/// Applies `base_volume` and any active fade ramp to an interleaved buffer,
/// stepping the fade gain once per frame and signalling completion.
pub fn apply_fade_gain(fade: &FadeState, base_volume: f32, channels: usize, buf: &mut [f32]) {
    let mut gain = fade.gain.load(Ordering::Relaxed);
    let step = fade.step.load(Ordering::Relaxed);

    if step == 0.0 {
        // Steady gain: skip the multiply near unity so bit-perfect output is
        // preserved (matches the tolerance the bit-perfect indicator uses).
        let m = base_volume * gain;
        if m >= 1.0 - crate::UNITY_VOLUME_TOLERANCE {
            return;
        }
        for s in buf.iter_mut() {
            *s *= m;
        }
        return;
    }

    let target = fade.target.load(Ordering::Relaxed);
    let ch = channels.max(1);
    let mut completed = 0u8;
    for (i, s) in buf.iter_mut().enumerate() {
        *s *= base_volume * gain;
        if completed == 0 && i % ch == ch - 1 {
            gain += step;
            if (step > 0.0 && gain >= target) || (step < 0.0 && gain <= target) {
                gain = target;
                completed = if target <= 0.0 { 2 } else { 1 };
            }
        }
    }
    fade.gain.store(gain, Ordering::Relaxed);
    if completed != 0 {
        fade.step.store(0.0, Ordering::Relaxed);
        fade.event.store(completed, Ordering::Relaxed);
    }
}

pub fn calculate_volume_scaled(volume: f32) -> f32 {
    let volume = volume as f64;

    let result = {
        if volume >= 0.99 {
            1.0
        } else if volume > 0.1 {
            f64::exp(3.91202300543 * volume) / 50.0
        } else {
            volume * 0.295751527165
        }
    };
    result as f32
}
