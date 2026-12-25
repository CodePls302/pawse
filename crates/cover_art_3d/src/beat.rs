//! Real-time bass/beat onset envelope detector driven by Pawse's live FFT
//! spectrum (`spectrum::Analyzer`).
//!
//! Produces a snappy, musical `pulse` (`0.0..=1.0`) that kicks on drum/bass
//! transients and decays smoothly between beats, settling cleanly to `0.0`
//! whenever audio pauses or goes silent.

const BASS_LOW_HZ: f32 = 30.0;
const BASS_HIGH_HZ: f32 = 170.0;
const PUNCH_HIGH_HZ: f32 = 420.0;
const FLOOR_DB: f32 = -66.0;
const CEIL_DB: f32 = -14.0;
const BASELINE_TAU: f32 = 0.42;
const ATTACK_TAU: f32 = 0.018;
const DECAY_TAU: f32 = 0.165;
const LEVEL_TAU: f32 = 0.09;
const ACTIVE_EPS: f32 = 0.004;

/// Live beat-reactive envelope tracker.
#[derive(Debug, Clone)]
pub struct BeatEnvelope {
    baseline: f32,
    pulse: f32,
    bass_level: f32,
}

impl Default for BeatEnvelope {
    fn default() -> Self {
        Self::new()
    }
}

impl BeatEnvelope {
    pub fn new() -> Self {
        Self {
            baseline: 0.0,
            pulse: 0.0,
            bass_level: 0.0,
        }
    }

    pub fn pulse(&self) -> f32 {
        self.pulse
    }

    pub fn bass_level(&self) -> f32 {
        self.bass_level
    }

    pub fn is_active(&self) -> bool {
        self.pulse > ACTIVE_EPS || self.bass_level > ACTIVE_EPS
    }

    pub fn reset(&mut self) {
        self.baseline = 0.0;
        self.pulse = 0.0;
        self.bass_level = 0.0;
    }

    /// Update envelope from current FFT `freqs` (Hz) and `levels` (dB).
    /// When `is_playing` is false, decays smoothly back to rest.
    pub fn update(&mut self, freqs: &[f32], levels: &[f32], dt: f32, is_playing: bool) {
        let dt = dt.clamp(0.0, 0.15);
        if dt <= 0.0 {
            return;
        }
        if !is_playing || freqs.is_empty() || levels.is_empty() {
            let decay = (-dt / DECAY_TAU).exp();
            self.pulse *= decay;
            self.bass_level *= decay;
            self.baseline *= decay;
            if self.pulse < ACTIVE_EPS {
                self.pulse = 0.0;
            }
            if self.bass_level < ACTIVE_EPS {
                self.bass_level = 0.0;
            }
            return;
        }

        let (bass, punch) = band_energies(freqs, levels);
        let energy = bass * 0.72 + punch * 0.28;

        // Smooth continuous bass breath.
        let lvl_alpha = 1.0 - (-dt / LEVEL_TAU).exp();
        self.bass_level += (energy - self.bass_level) * lvl_alpha;

        // Positive transient above adaptive moving baseline = beat kick.
        let excess = (energy - self.baseline).max(0.0);
        let onset = (excess * 2.9 + energy * 0.28).clamp(0.0, 1.0);

        let base_alpha = 1.0 - (-dt / BASELINE_TAU).exp();
        self.baseline += (energy - self.baseline) * base_alpha;

        if onset > self.pulse {
            let att = 1.0 - (-dt / ATTACK_TAU).exp();
            self.pulse += (onset - self.pulse) * att;
        } else {
            let dec = (-dt / DECAY_TAU).exp();
            self.pulse = onset + (self.pulse - onset) * dec;
        }
        self.pulse = self.pulse.clamp(0.0, 1.0);
    }
}

fn db_to_norm(db: f32) -> f32 {
    ((db - FLOOR_DB) / (CEIL_DB - FLOOR_DB)).clamp(0.0, 1.0)
}

fn band_energies(freqs: &[f32], levels: &[f32]) -> (f32, f32) {
    let mut bass_sum = 0.0_f32;
    let mut bass_peak = 0.0_f32;
    let mut bass_n = 0usize;
    let mut punch_sum = 0.0_f32;
    let mut punch_n = 0usize;

    for (&hz, &db) in freqs.iter().zip(levels) {
        if hz < BASS_LOW_HZ {
            continue;
        }
        if hz <= BASS_HIGH_HZ {
            let v = db_to_norm(db);
            bass_sum += v;
            bass_peak = bass_peak.max(v);
            bass_n += 1;
        } else if hz <= PUNCH_HIGH_HZ {
            punch_sum += db_to_norm(db);
            punch_n += 1;
        }
    }

    let bass = if bass_n > 0 {
        let avg = bass_sum / bass_n as f32;
        avg * 0.55 + bass_peak * 0.45
    } else {
        0.0
    };
    let punch = if punch_n > 0 {
        punch_sum / punch_n as f32
    } else {
        0.0
    };
    (bass, punch)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_freqs() -> Vec<f32> {
        (0..64)
            .map(|i| spectrum::frequency(i as f32 / 63.0))
            .collect()
    }

    #[test]
    fn bass_kick_triggers_pulse_and_decays_cleanly_on_pause() {
        let freqs = test_freqs();
        let quiet = vec![-80.0_f32; 64];
        let mut kick = vec![-60.0_f32; 64];
        for (i, &hz) in freqs.iter().enumerate() {
            if (40.0..=150.0).contains(&hz) {
                kick[i] = -18.0;
            }
        }

        let mut env = BeatEnvelope::new();
        for _ in 0..5 {
            env.update(&freqs, &quiet, 0.02, true);
        }
        assert!(env.pulse() < 0.02);

        // Hit with a bass transient.
        env.update(&freqs, &kick, 0.02, true);
        env.update(&freqs, &kick, 0.02, true);
        let peak = env.pulse();
        assert!(peak > 0.5, "expected strong beat pulse on kick, got {peak}");

        // Pause -> decays smoothly to zero.
        for _ in 0..60 {
            env.update(&freqs, &kick, 0.03, false);
        }
        assert!(!env.is_active());
        assert_eq!(env.pulse(), 0.0);
    }
}
