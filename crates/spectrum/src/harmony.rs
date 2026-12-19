//! Musical harmony & pitch analyzer: extracts time-aligned chords, melody/polyphonic
//! notes, musical key, and BPM from decoded mono PCM audio using `realfft`.
//!
//! Designed to run off the UI thread via incremental [`HarmonyAnalyzer::push_mono`]
//! calls so long tracks stay responsive and support cancellation & progress reporting.

use std::f32::consts::TAU;
use std::sync::Arc;

use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};

/// Lowest MIDI note tracked for note detection (C2 ≈ 65.41 Hz).
pub const MIN_MIDI_NOTE: u8 = 36;
/// Highest MIDI note tracked for note detection (C7 ≈ 2093.0 Hz).
pub const MAX_MIDI_NOTE: u8 = 96;
const NUM_PITCHES: usize = (MAX_MIDI_NOTE - MIN_MIDI_NOTE + 1) as usize;

/// Pitch class names (0 = C .. 11 = B).
pub const PITCH_CLASS_NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

/// Supported chord qualities matched against the 12-bin chromagram.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChordQuality {
    Major,
    Minor,
    Dominant7,
    Major7,
    Minor7,
    Diminished,
    Augmented,
    Sus2,
    Sus4,
    Power,
}

impl ChordQuality {
    pub const ALL: [ChordQuality; 10] = [
        ChordQuality::Major,
        ChordQuality::Minor,
        ChordQuality::Dominant7,
        ChordQuality::Major7,
        ChordQuality::Minor7,
        ChordQuality::Diminished,
        ChordQuality::Augmented,
        ChordQuality::Sus2,
        ChordQuality::Sus4,
        ChordQuality::Power,
    ];

    /// Semitone intervals above the root.
    pub fn intervals(self) -> &'static [u8] {
        match self {
            ChordQuality::Major => &[0, 4, 7],
            ChordQuality::Minor => &[0, 3, 7],
            ChordQuality::Dominant7 => &[0, 4, 7, 10],
            ChordQuality::Major7 => &[0, 4, 7, 11],
            ChordQuality::Minor7 => &[0, 3, 7, 10],
            ChordQuality::Diminished => &[0, 3, 6],
            ChordQuality::Augmented => &[0, 4, 8],
            ChordQuality::Sus2 => &[0, 2, 7],
            ChordQuality::Sus4 => &[0, 5, 7],
            ChordQuality::Power => &[0, 7],
        }
    }

    pub fn suffix(self) -> &'static str {
        match self {
            ChordQuality::Major => "",
            ChordQuality::Minor => "m",
            ChordQuality::Dominant7 => "7",
            ChordQuality::Major7 => "maj7",
            ChordQuality::Minor7 => "m7",
            ChordQuality::Diminished => "dim",
            ChordQuality::Augmented => "aug",
            ChordQuality::Sus2 => "sus2",
            ChordQuality::Sus4 => "sus4",
            ChordQuality::Power => "5",
        }
    }

    /// Mild parsimony weight: triads win over 7th chords unless the 7th degree
    /// genuinely carries strong energy.
    fn parsimony_bias(self) -> f32 {
        match self {
            ChordQuality::Major | ChordQuality::Minor => 1.04,
            ChordQuality::Power => 0.92,
            ChordQuality::Diminished
            | ChordQuality::Augmented
            | ChordQuality::Sus2
            | ChordQuality::Sus4 => 0.97,
            ChordQuality::Dominant7 | ChordQuality::Major7 | ChordQuality::Minor7 => 0.99,
        }
    }
}

/// Musical key modality.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyMode {
    Major,
    Minor,
}

impl KeyMode {
    pub fn label(self) -> &'static str {
        match self {
            KeyMode::Major => "Major",
            KeyMode::Minor => "Minor",
        }
    }
}

/// Estimated overall musical key of a track.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DetectedKey {
    pub root: u8,
    pub mode: KeyMode,
    pub confidence: f32,
}

impl DetectedKey {
    pub fn label(self) -> String {
        format!(
            "{} {}",
            PITCH_CLASS_NAMES[(self.root % 12) as usize],
            self.mode.label()
        )
    }
}

/// A detected chord span with musical voicing ready for MIDI export.
#[derive(Debug, Clone, PartialEq)]
pub struct DetectedChord {
    pub root: u8,
    pub quality: ChordQuality,
    pub start_s: f32,
    pub duration_s: f32,
    pub confidence: f32,
    /// Playable MIDI note numbers (around C3–B4) representing this chord.
    pub midi_notes: Vec<u8>,
}

impl DetectedChord {
    pub fn symbol(&self) -> String {
        format!(
            "{}{}",
            PITCH_CLASS_NAMES[(self.root % 12) as usize],
            self.quality.suffix()
        )
    }
}

/// A detected pitched note event.
#[derive(Debug, Clone, PartialEq)]
pub struct DetectedNote {
    pub midi: u8,
    pub start_s: f32,
    pub duration_s: f32,
    /// MIDI velocity (`1..=127`).
    pub velocity: u8,
}

/// MIDI channel (0-based) reserved for General MIDI percussion (1-based Channel 10).
pub const GM_DRUM_CHANNEL: u8 = 9;

/// Instrument families recognised by multi-instrument transcription (the YourMT3+
/// `mc13_full_plus` class set), each pinned to a General MIDI program and a fixed,
/// non-colliding MIDI channel so exported files open cleanly in any DAW.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum InstrumentClass {
    AcousticPiano,
    ElectricPiano,
    GuitarClean,
    GuitarDistortion,
    Bass,
    Organ,
    Strings,
    Brass,
    Reed,
    Drums,
    Pipe,
    ChromaticPercussion,
    SynthLead,
    SynthPad,
    Vocal,
    Other,
}

impl InstrumentClass {
    /// Every class, ordered by MIDI channel (`0..=15`).
    pub const ALL: [InstrumentClass; 16] = [
        InstrumentClass::AcousticPiano,
        InstrumentClass::ElectricPiano,
        InstrumentClass::GuitarClean,
        InstrumentClass::GuitarDistortion,
        InstrumentClass::Bass,
        InstrumentClass::Organ,
        InstrumentClass::Strings,
        InstrumentClass::Brass,
        InstrumentClass::Reed,
        InstrumentClass::Drums,
        InstrumentClass::Pipe,
        InstrumentClass::ChromaticPercussion,
        InstrumentClass::SynthLead,
        InstrumentClass::SynthPad,
        InstrumentClass::Vocal,
        InstrumentClass::Other,
    ];

    /// General MIDI program (0-based) written in the track's Program Change.
    /// Drums return `0`; percussion is selected by channel, not program.
    pub fn gm_program(self) -> u8 {
        match self {
            InstrumentClass::AcousticPiano => 0,
            InstrumentClass::ElectricPiano => 4,
            InstrumentClass::GuitarClean => 24,
            InstrumentClass::GuitarDistortion => 30,
            InstrumentClass::Bass => 33,
            InstrumentClass::Organ => 16,
            InstrumentClass::Strings => 48,
            InstrumentClass::Brass => 61,
            InstrumentClass::Reed => 65,
            InstrumentClass::Pipe => 73,
            InstrumentClass::ChromaticPercussion => 8,
            InstrumentClass::SynthLead => 80,
            InstrumentClass::SynthPad => 88,
            InstrumentClass::Vocal => 52,
            InstrumentClass::Drums | InstrumentClass::Other => 0,
        }
    }

    /// Deterministic 0-based MIDI channel. Every class owns a distinct channel and
    /// drums always sit on the GM percussion channel 9 (1-based Channel 10).
    pub fn midi_channel(self) -> u8 {
        match self {
            InstrumentClass::AcousticPiano => 0,
            InstrumentClass::ElectricPiano => 1,
            InstrumentClass::GuitarClean => 2,
            InstrumentClass::GuitarDistortion => 3,
            InstrumentClass::Bass => 4,
            InstrumentClass::Organ => 5,
            InstrumentClass::Strings => 6,
            InstrumentClass::Brass => 7,
            InstrumentClass::Reed => 8,
            InstrumentClass::Drums => GM_DRUM_CHANNEL,
            InstrumentClass::Pipe => 10,
            InstrumentClass::ChromaticPercussion => 11,
            InstrumentClass::SynthLead => 12,
            InstrumentClass::SynthPad => 13,
            InstrumentClass::Vocal => 14,
            InstrumentClass::Other => 15,
        }
    }

    pub fn is_drum(self) -> bool {
        self == InstrumentClass::Drums
    }

    /// Human-readable name, also used as the SMF Track Name.
    pub fn label(self) -> &'static str {
        match self {
            InstrumentClass::AcousticPiano => "Acoustic Piano",
            InstrumentClass::ElectricPiano => "Electric Piano",
            InstrumentClass::GuitarClean => "Guitar (Clean)",
            InstrumentClass::GuitarDistortion => "Guitar (Distortion)",
            InstrumentClass::Bass => "Bass",
            InstrumentClass::Organ => "Organ",
            InstrumentClass::Strings => "Strings",
            InstrumentClass::Brass => "Brass",
            InstrumentClass::Reed => "Reed",
            InstrumentClass::Drums => "Drums",
            InstrumentClass::Pipe => "Pipe",
            InstrumentClass::ChromaticPercussion => "Chromatic Percussion",
            InstrumentClass::SynthLead => "Synth Lead",
            InstrumentClass::SynthPad => "Synth Pad",
            InstrumentClass::Vocal => "Vocal",
            InstrumentClass::Other => "Other",
        }
    }
}

/// All notes transcribed for one instrument class.
#[derive(Debug, Clone, PartialEq)]
pub struct DetectedInstrumentTrack {
    pub class: InstrumentClass,
    pub gm_program: u8,
    /// 0-based MIDI channel (`9` = GM percussion).
    pub midi_channel: u8,
    pub is_drum: bool,
    /// Sorted by `start_s`, then `midi`. For drums `midi` is the GM percussion key.
    pub notes: Vec<DetectedNote>,
}

impl DetectedInstrumentTrack {
    /// A track carrying the class's canonical GM program and channel.
    pub fn new(class: InstrumentClass, notes: Vec<DetectedNote>) -> Self {
        Self {
            class,
            gm_program: class.gm_program(),
            midi_channel: class.midi_channel(),
            is_drum: class.is_drum(),
            notes,
        }
    }
}

/// Which analysis produced a [`HarmonyAnalysis`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TranscriptionEngine {
    /// Neural multi-instrument transcription (YourMT3+) plus chords/key/BPM.
    MultiInstrumentNeural,
    /// The built-in chromagram/salience analyzer only.
    #[default]
    FastHarmonyOnly,
}

/// Full chord, note, key, and tempo analysis result for a track.
#[derive(Debug, Clone, PartialEq)]
pub struct HarmonyAnalysis {
    pub duration_s: f32,
    pub bpm: f32,
    pub key: DetectedKey,
    pub chords: Vec<DetectedChord>,
    /// Pitched notes. With neural transcription this is every non-drum note of
    /// [`Self::instruments`] merged and sorted by `start_s`, then `midi`.
    pub notes: Vec<DetectedNote>,
    /// Per-instrument transcription; empty for [`TranscriptionEngine::FastHarmonyOnly`].
    pub instruments: Vec<DetectedInstrumentTrack>,
    pub engine: TranscriptionEngine,
}

/// Format a MIDI note number (`0..=127`) as e.g. `"C4"`, `"A4"`, `"F#3"`.
pub fn midi_note_name(midi: u8) -> String {
    let pc = (midi % 12) as usize;
    let octave = (midi as i32 / 12) - 1;
    format!("{}{octave}", PITCH_CLASS_NAMES[pc])
}

/// Frequency in Hz of a MIDI note number (`A4 = 69 = 440 Hz`).
pub fn midi_to_hz(midi: u8) -> f32 {
    440.0 * 2.0_f32.powf((f32::from(midi) - 69.0) / 12.0)
}

/// Construct a pleasant, balanced MIDI voicing around octave 3–4 for a chord.
pub fn chord_voicing(root: u8, quality: ChordQuality) -> Vec<u8> {
    let root_pc = root % 12;
    // Place root in C3..B3 (48..=59).
    let base = 48 + root_pc;
    quality
        .intervals()
        .iter()
        .map(|&iv| (base + iv).min(127))
        .collect()
}

/// Streaming mono audio analyzer that extracts chromagrams, pitch salience,
/// and onset strength frames, then decodes chords, notes, key, and BPM.
pub struct HarmonyAnalyzer {
    sample_rate: u32,
    fft_size: usize,
    hop_size: usize,
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    input: Vec<f32>,
    output: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    mag: Vec<f32>,
    prev_mag: Vec<f32>,
    pending: Vec<f32>,
    total_samples: u64,
    frame_chromas: Vec<[f32; 12]>,
    frame_energies: Vec<f32>,
    frame_pitches: Vec<[f32; NUM_PITCHES]>,
    onset_flux: Vec<f32>,
}

impl HarmonyAnalyzer {
    pub fn new(sample_rate: u32) -> Self {
        let sample_rate = sample_rate.max(8_000);
        // 8192 at 44.1/48kHz gives ~5.4 Hz bin resolution (cleanly resolves C2 vs C#2);
        // 4096 at lower sample rates keeps hop latency snappy.
        let fft_size = if sample_rate >= 32_000 { 8_192 } else { 4_096 };
        let hop_size = fft_size / 4;
        let mut planner = RealFftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(fft_size);
        let window: Vec<f32> = (0..fft_size)
            .map(|n| 0.5 * (1.0 - (TAU * n as f32 / fft_size as f32).cos()))
            .collect();
        let bins = fft_size / 2 + 1;
        Self {
            sample_rate,
            fft_size,
            hop_size,
            input: fft.make_input_vec(),
            output: fft.make_output_vec(),
            scratch: fft.make_scratch_vec(),
            fft,
            window,
            mag: vec![0.0; bins],
            prev_mag: vec![0.0; bins],
            pending: Vec::with_capacity(fft_size * 2),
            total_samples: 0,
            frame_chromas: Vec::new(),
            frame_energies: Vec::new(),
            frame_pitches: Vec::new(),
            onset_flux: Vec::new(),
        }
    }

    pub fn push_mono(&mut self, samples: &[f32]) {
        if samples.is_empty() {
            return;
        }
        self.total_samples += samples.len() as u64;
        self.pending.extend_from_slice(samples);
        while self.pending.len() >= self.fft_size {
            self.process_window();
            self.pending.drain(..self.hop_size);
        }
    }

    fn process_window(&mut self) {
        let mut rms_acc = 0.0_f32;
        for i in 0..self.fft_size {
            let s = self.pending[i];
            rms_acc += s * s;
            self.input[i] = s * self.window[i];
        }
        let rms = (rms_acc / self.fft_size as f32).sqrt();
        if self
            .fft
            .process_with_scratch(&mut self.input, &mut self.output, &mut self.scratch)
            .is_err()
        {
            return;
        }

        let norm = 2.0 / self.fft_size as f32;
        let mut flux = 0.0_f32;
        for (i, c) in self.output.iter().enumerate() {
            let m = c.norm() * norm;
            let diff = m - self.prev_mag[i];
            if diff > 0.0 {
                flux += diff;
            }
            self.mag[i] = m;
            self.prev_mag[i] = m;
        }
        self.onset_flux.push(flux);

        let bin_hz = self.sample_rate as f32 / self.fft_size as f32;
        let max_bin = self.mag.len().saturating_sub(1);

        // Assign each FFT bin exclusively to its nearest MIDI semitone (C2..=C7)
        // so adjacent semitones never share or steal a peak bin.
        let mut raw_pitch = [0.0_f32; NUM_PITCHES];
        let min_hz = midi_to_hz(MIN_MIDI_NOTE) * 0.96;
        let max_hz = midi_to_hz(MAX_MIDI_NOTE) * 1.04;
        let b_start = ((min_hz / bin_hz).floor() as usize).clamp(1, max_bin);
        let b_end = ((max_hz / bin_hz).ceil() as usize).clamp(b_start, max_bin);
        for (b, &mag) in self.mag.iter().enumerate().take(b_end + 1).skip(b_start) {
            let hz = b as f32 * bin_hz;
            let midi_f = 69.0 + 12.0 * (hz / 440.0).log2();
            let nearest = midi_f.round() as i32;
            if nearest < i32::from(MIN_MIDI_NOTE) || nearest > i32::from(MAX_MIDI_NOTE) {
                continue;
            }
            let dist = (midi_f - nearest as f32).abs();
            if dist <= 0.45 {
                let idx = (nearest - i32::from(MIN_MIDI_NOTE)) as usize;
                let weighted = mag * (1.0 - dist * 0.6);
                if weighted > raw_pitch[idx] {
                    raw_pitch[idx] = weighted;
                }
            }
        }

        // Build 12-bin chromagram across C2..C6 (MIDI 36..=84), gating out
        // Hann window sidelobes so inactive pitch classes stay genuinely quiet.
        let mut chroma = [0.0_f32; 12];
        let pitch_peak = raw_pitch[..=48].iter().copied().fold(0.0_f32, f32::max);
        let chroma_gate = pitch_peak * 0.08;
        for (idx, &amp) in raw_pitch.iter().enumerate() {
            let midi = MIN_MIDI_NOTE + idx as u8;
            if midi > 84 {
                break;
            }
            if amp < chroma_gate {
                continue;
            }
            // Weight mid-register fundamentals slightly higher than extreme sub/air.
            let reg_weight = if (45..=76).contains(&midi) { 1.0 } else { 0.72 };
            let val = amp.powf(0.85) * reg_weight;
            chroma[(midi % 12) as usize] += val;
        }

        // Fundamental salience for note detection: reward harmonics (2f, 3f) and
        // damp octave/fifth overtones when a strong fundamental already exists below.
        let mut salience = [0.0_f32; NUM_PITCHES];
        for idx in 0..NUM_PITCHES {
            let f1 = raw_pitch[idx];
            if f1 < 1e-4 {
                continue;
            }
            let h2 = if idx + 12 < NUM_PITCHES {
                raw_pitch[idx + 12]
            } else {
                0.0
            };
            let h3 = if idx + 19 < NUM_PITCHES {
                raw_pitch[idx + 19]
            } else {
                0.0
            };
            let mut score = f1 + 0.32 * h2 + 0.14 * h3;
            // Suppress 2nd harmonic ghost if an octave below is significantly stronger.
            if idx >= 12 && raw_pitch[idx - 12] > f1 * 1.15 {
                score *= 0.25;
            }
            // Suppress 3rd harmonic ghost (octave + fifth above a strong fundamental).
            if idx >= 19 && raw_pitch[idx - 19] > f1 * 1.35 {
                score *= 0.35;
            }
            salience[idx] = score;
        }

        self.frame_chromas.push(chroma);
        self.frame_energies.push(rms);
        self.frame_pitches.push(salience);
    }

    pub fn finish(mut self) -> HarmonyAnalysis {
        // Flush any trailing partial buffer (if at least half a window) by zero-padding.
        if self.pending.len() >= self.fft_size / 2 {
            self.pending.resize(self.fft_size, 0.0);
            self.process_window();
        }

        let duration_s = self.total_samples as f32 / self.sample_rate as f32;
        let hop_s = self.hop_size as f32 / self.sample_rate as f32;

        let bpm = estimate_bpm(&self.onset_flux, hop_s);
        let key = detect_key(&self.frame_chromas, &self.frame_energies);
        let chords = decode_chords(&self.frame_chromas, &self.frame_energies, hop_s, duration_s);
        let notes = extract_notes(&self.frame_pitches, &self.frame_energies, hop_s, duration_s);

        HarmonyAnalysis {
            duration_s,
            bpm,
            key,
            chords,
            notes,
            instruments: Vec::new(),
            engine: TranscriptionEngine::FastHarmonyOnly,
        }
    }
}

/// Convenience one-shot helper for in-memory mono PCM buffers.
pub fn analyze_mono_samples(samples: &[f32], sample_rate: u32) -> HarmonyAnalysis {
    let mut analyzer = HarmonyAnalyzer::new(sample_rate);
    analyzer.push_mono(samples);
    analyzer.finish()
}

// ---- Chord recognition with Viterbi temporal smoothing ---------------------

const NUM_CHORD_STATES: usize = 12 * ChordQuality::ALL.len() + 1;
const NO_CHORD_STATE: usize = NUM_CHORD_STATES - 1;

fn build_chord_templates() -> Vec<[f32; 12]> {
    let mut templates = Vec::with_capacity(12 * ChordQuality::ALL.len());
    for root in 0..12u8 {
        for &quality in &ChordQuality::ALL {
            let mut tpl = [0.0_f32; 12];
            for (pos, &iv) in quality.intervals().iter().enumerate() {
                let pc = ((root + iv) % 12) as usize;
                // Root gets slight emphasis; 3rd/5th strong; 7th/extensions clear.
                tpl[pc] = match pos {
                    0 => 1.15,
                    1 => 1.0,
                    2 => 0.95,
                    _ => 0.85,
                };
            }
            let norm = tpl.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-6);
            for v in &mut tpl {
                *v /= norm;
            }
            templates.push(tpl);
        }
    }
    templates
}

fn state_to_chord(state: usize) -> Option<(u8, ChordQuality)> {
    if state >= NO_CHORD_STATE {
        return None;
    }
    let q_len = ChordQuality::ALL.len();
    let root = (state / q_len) as u8;
    let quality = ChordQuality::ALL[state % q_len];
    Some((root, quality))
}

fn decode_chords(
    chromas: &[[f32; 12]],
    energies: &[f32],
    hop_s: f32,
    duration_s: f32,
) -> Vec<DetectedChord> {
    let n_frames = chromas.len();
    if n_frames == 0 {
        return Vec::new();
    }

    let max_rms = energies.iter().copied().fold(0.0_f32, f32::max).max(1e-5);
    let silence_rms = (max_rms * 0.04).max(0.002);

    // Light 3-frame box smoothing on chroma to calm transient percussion spikes.
    let mut smooth_chroma = vec![[0.0_f32; 12]; n_frames];
    for (t, smoothed) in smooth_chroma.iter_mut().enumerate().take(n_frames) {
        let lo = t.saturating_sub(1);
        let hi = (t + 1).min(n_frames - 1);
        let denom = (hi - lo + 1) as f32;
        for (c, dst) in smoothed.iter_mut().enumerate() {
            let mut acc = 0.0;
            for frame in &chromas[lo..=hi] {
                acc += frame[c];
            }
            *dst = acc / denom;
        }
    }

    let templates = build_chord_templates();
    // Emission scores per frame and state.
    let mut emissions = vec![vec![0.0_f32; NUM_CHORD_STATES]; n_frames];
    for t in 0..n_frames {
        let chroma = &smooth_chroma[t];
        let norm = chroma.iter().map(|v| v * v).sum::<f32>().sqrt();
        if energies[t] < silence_rms || norm < 1e-4 {
            emissions[t][NO_CHORD_STATE] = 1.0;
            continue;
        }
        let mut c_norm = [0.0_f32; 12];
        for i in 0..12 {
            c_norm[i] = chroma[i] / norm;
        }
        let mut best_chord_score = 0.0_f32;
        for (s, tpl) in templates.iter().enumerate() {
            let (_, quality) = state_to_chord(s).unwrap();
            let mut dot = 0.0_f32;
            let mut out_of_chord = 0.0_f32;
            for i in 0..12 {
                if tpl[i] > 0.0 {
                    dot += c_norm[i] * tpl[i];
                } else {
                    out_of_chord += c_norm[i] * c_norm[i];
                }
            }
            // Reward matching chord tones and lightly penalize strong non-chord tones.
            let score = (dot * quality.parsimony_bias() - 0.18 * out_of_chord).max(0.0);
            emissions[t][s] = score;
            best_chord_score = best_chord_score.max(score);
        }
        emissions[t][NO_CHORD_STATE] = if best_chord_score < 0.32 { 0.55 } else { 0.1 };
    }

    // Viterbi decoding: penalize switching chord states so segments are musical.
    let change_penalty = 0.52_f32;
    let mut dp = emissions[0].clone();
    let mut back = vec![vec![0u16; NUM_CHORD_STATES]; n_frames];

    for t in 1..n_frames {
        let mut next_dp = vec![f32::NEG_INFINITY; NUM_CHORD_STATES];
        // Find global best previous state in O(S) so total Viterbi is O(T * S)!
        let mut best_prev_state = 0usize;
        let mut best_prev_val = dp[0];
        for (s, &v) in dp.iter().enumerate().skip(1) {
            if v > best_prev_val {
                best_prev_val = v;
                best_prev_state = s;
            }
        }
        for s in 0..NUM_CHORD_STATES {
            let stay_val = dp[s];
            let switch_val = best_prev_val - change_penalty;
            if stay_val >= switch_val {
                next_dp[s] = stay_val + emissions[t][s];
                back[t][s] = s as u16;
            } else {
                next_dp[s] = switch_val + emissions[t][s];
                back[t][s] = best_prev_state as u16;
            }
        }
        dp = next_dp;
    }

    let mut path = vec![0usize; n_frames];
    let mut best_last = 0usize;
    for s in 1..NUM_CHORD_STATES {
        if dp[s] > dp[best_last] {
            best_last = s;
        }
    }
    path[n_frames - 1] = best_last;
    for t in (1..n_frames).rev() {
        path[t - 1] = back[t][path[t]] as usize;
    }

    // Collapse contiguous runs into DetectedChord spans.
    let min_chord_s = (0.22_f32).min(duration_s * 0.45);
    let mut chords = Vec::new();
    let mut run_start = 0usize;
    while run_start < n_frames {
        let state = path[run_start];
        let mut run_end = run_start + 1;
        while run_end < n_frames && path[run_end] == state {
            run_end += 1;
        }
        if let Some((root, quality)) = state_to_chord(state) {
            let start_s = run_start as f32 * hop_s;
            let end_s = (run_end as f32 * hop_s).min(duration_s.max(start_s + hop_s));
            let dur = (end_s - start_s).max(hop_s);
            if dur >= min_chord_s {
                let conf = (run_start..run_end)
                    .map(|t| emissions[t][state])
                    .sum::<f32>()
                    / (run_end - run_start) as f32;
                chords.push(DetectedChord {
                    root,
                    quality,
                    start_s,
                    duration_s: dur,
                    confidence: conf.clamp(0.0, 1.0),
                    midi_notes: chord_voicing(root, quality),
                });
            }
        }
        run_start = run_end;
    }

    // Merge adjacent identical chords if a tiny N-gap was dropped between them.
    let mut merged: Vec<DetectedChord> = Vec::with_capacity(chords.len());
    for chord in chords {
        if let Some(prev) = merged.last_mut()
            && prev.root == chord.root
            && prev.quality == chord.quality
            && (chord.start_s - (prev.start_s + prev.duration_s)).abs() < hop_s * 2.5
        {
            let new_end = chord.start_s + chord.duration_s;
            prev.duration_s = new_end - prev.start_s;
            prev.confidence = (prev.confidence + chord.confidence) * 0.5;
            continue;
        }
        merged.push(chord);
    }
    merged
}

// ---- Polyphonic / melody note extraction -----------------------------------

fn extract_notes(
    frame_pitches: &[[f32; NUM_PITCHES]],
    energies: &[f32],
    hop_s: f32,
    duration_s: f32,
) -> Vec<DetectedNote> {
    let n_frames = frame_pitches.len();
    if n_frames == 0 {
        return Vec::new();
    }

    let global_peak = frame_pitches
        .iter()
        .flat_map(|row| row.iter().copied())
        .fold(0.0_f32, f32::max);
    if global_peak < 1e-4 {
        return Vec::new();
    }
    let max_rms = energies.iter().copied().fold(0.0_f32, f32::max).max(1e-5);
    let silence_rms = (max_rms * 0.04).max(0.002);

    // Per-frame active pitch mask (up to 4 strongest local peaks per frame).
    const MAX_POLYPHONY: usize = 4;
    let mut active = vec![[0.0_f32; NUM_PITCHES]; n_frames];
    for t in 0..n_frames {
        if energies[t] < silence_rms {
            continue;
        }
        let row = &frame_pitches[t];
        let frame_max = row.iter().copied().fold(0.0_f32, f32::max);
        if frame_max < global_peak * 0.08 {
            continue;
        }
        let thresh = (frame_max * 0.34).max(global_peak * 0.09);

        let mut peaks: Vec<(usize, f32)> = Vec::new();
        for i in 0..NUM_PITCHES {
            let v = row[i];
            if v < thresh {
                continue;
            }
            let left = if i > 0 { row[i - 1] } else { 0.0 };
            let right = if i + 1 < NUM_PITCHES { row[i + 1] } else { 0.0 };
            if v >= left && v >= right {
                peaks.push((i, v));
            }
        }
        peaks.sort_by(|a, b| b.1.total_cmp(&a.1));
        for (idx, val) in peaks.into_iter().take(MAX_POLYPHONY) {
            active[t][idx] = val;
        }
    }

    // Bridge 1-frame dropouts and extract contiguous note spans with min duration filter.
    let min_dur_s = (0.08_f32).min(duration_s * 0.4);
    let mut notes = Vec::new();

    for idx in 0..NUM_PITCHES {
        let midi = MIN_MIDI_NOTE + idx as u8;
        let mut t = 0usize;
        while t < n_frames {
            if active[t][idx] <= 0.0 {
                t += 1;
                continue;
            }
            let start = t;
            let mut peak_val = active[t][idx];
            t += 1;
            while t < n_frames {
                if active[t][idx] > 0.0 {
                    peak_val = peak_val.max(active[t][idx]);
                    t += 1;
                } else if t + 1 < n_frames && active[t + 1][idx] > 0.0 {
                    // Bridge 1-frame transient dip.
                    t += 1;
                } else {
                    break;
                }
            }
            let end = t;
            let start_s = start as f32 * hop_s;
            let end_s = (end as f32 * hop_s).min(duration_s.max(start_s + hop_s));
            let dur_s = (end_s - start_s).max(hop_s);
            if dur_s >= min_dur_s {
                let norm_vel = (peak_val / global_peak).sqrt().clamp(0.25, 1.0);
                let velocity = (norm_vel * 112.0).round().clamp(32.0, 120.0) as u8;
                notes.push(DetectedNote {
                    midi,
                    start_s,
                    duration_s: dur_s,
                    velocity,
                });
            }
        }
    }

    notes.sort_by(|a, b| {
        a.start_s
            .total_cmp(&b.start_s)
            .then_with(|| a.midi.cmp(&b.midi))
    });
    notes
}

// ---- Musical key detection (Krumhansl-Schmuckler profiles) -----------------

const MAJOR_PROFILE: [f32; 12] = [
    6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
];
const MINOR_PROFILE: [f32; 12] = [
    6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
];

fn detect_key(chromas: &[[f32; 12]], energies: &[f32]) -> DetectedKey {
    if chromas.is_empty() {
        return DetectedKey {
            root: 0,
            mode: KeyMode::Major,
            confidence: 0.0,
        };
    }
    let mut sum = [0.0_f32; 12];
    for (chroma, &e) in chromas.iter().zip(energies) {
        let w = e.max(1e-4);
        for i in 0..12 {
            sum[i] += chroma[i] * w;
        }
    }
    let mean = sum.iter().sum::<f32>() / 12.0;
    let mut centered = [0.0_f32; 12];
    let mut var_x = 0.0_f32;
    for i in 0..12 {
        centered[i] = sum[i] - mean;
        var_x += centered[i] * centered[i];
    }
    if var_x < 1e-8 {
        return DetectedKey {
            root: 0,
            mode: KeyMode::Major,
            confidence: 0.0,
        };
    }

    let mut best = DetectedKey {
        root: 0,
        mode: KeyMode::Major,
        confidence: -1.0,
    };

    for (mode, profile) in [
        (KeyMode::Major, &MAJOR_PROFILE),
        (KeyMode::Minor, &MINOR_PROFILE),
    ] {
        let p_mean = profile.iter().sum::<f32>() / 12.0;
        let mut p_var = 0.0_f32;
        for &p in profile {
            p_var += (p - p_mean) * (p - p_mean);
        }
        let denom = (var_x * p_var).sqrt().max(1e-8);

        for root in 0..12u8 {
            let mut cov = 0.0_f32;
            for (i, &p) in profile.iter().enumerate() {
                let pc = (i + root as usize) % 12;
                cov += centered[pc] * (p - p_mean);
            }
            let corr = cov / denom;
            if corr > best.confidence {
                best = DetectedKey {
                    root,
                    mode,
                    confidence: corr,
                };
            }
        }
    }

    best.confidence = best.confidence.clamp(0.0, 1.0);
    best
}

// ---- BPM estimation (onset-strength autocorrelation) -----------------------

fn estimate_bpm(onset_flux: &[f32], hop_s: f32) -> f32 {
    const FALLBACK_BPM: f32 = 120.0;
    if onset_flux.len() < 16 || hop_s <= 0.0 {
        return FALLBACK_BPM;
    }

    // High-pass / local-mean subtract onset envelope so steady drones don't bias lag.
    let n = onset_flux.len();
    let mean = onset_flux.iter().sum::<f32>() / n as f32;
    let env: Vec<f32> = onset_flux.iter().map(|&v| (v - mean).max(0.0)).collect();
    let energy: f32 = env.iter().map(|&v| v * v).sum();
    if energy < 1e-6 {
        return FALLBACK_BPM;
    }

    let min_lag = ((60.0 / 180.0) / hop_s).floor().max(2.0) as usize;
    let max_lag = (1.0 / hop_s).ceil() as usize; // 60 BPM = 1.0 s/beat
    let max_lag = max_lag.min(n / 2);
    if min_lag >= max_lag {
        return FALLBACK_BPM;
    }

    let mut best_lag = min_lag;
    let mut best_score = 0.0_f32;
    for lag in min_lag..=max_lag {
        let mut acc = 0.0_f32;
        let count = n - lag;
        for i in 0..count {
            acc += env[i] * env[i + lag];
        }
        let ac = acc / count as f32;
        let bpm = 60.0 / (lag as f32 * hop_s);
        // Gentle log-normal tempo prior centered near 118 BPM to prefer musical octave.
        let log_dist = (bpm / 118.0).ln();
        let prior = (-0.5 * (log_dist / 0.55).powi(2)).exp();
        let score = ac * (0.72 + 0.28 * prior);
        if score > best_score {
            best_score = score;
            best_lag = lag;
        }
    }

    if best_score <= 1e-7 {
        return FALLBACK_BPM;
    }
    let bpm = 60.0 / (best_lag as f32 * hop_s);
    (bpm.clamp(60.0, 180.0)).round()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synth_chord_segment(midi_notes: &[u8], dur_s: f32, sample_rate: u32, out: &mut Vec<f32>) {
        let frames = (dur_s * sample_rate as f32).round() as usize;
        let amp = 0.7 / (midi_notes.len().max(1) as f32);
        for n in 0..frames {
            let t = n as f32 / sample_rate as f32;
            // Smooth 15ms fade-in/out to avoid click artifacts.
            let env = (t / 0.015).min(1.0).min(((dur_s - t) / 0.015).min(1.0));
            let mut s = 0.0_f32;
            for &m in midi_notes {
                let f = midi_to_hz(m);
                s += (TAU * f * t).sin() + 0.22 * (TAU * 2.0 * f * t).sin();
            }
            out.push(s * amp * env);
        }
    }

    #[test]
    fn detects_pure_sine_note_accurately() {
        let sr = 44_100u32;
        let mut pcm = Vec::new();
        // A4 = MIDI 69 (440 Hz) for 1.2s
        synth_chord_segment(&[69], 1.2, sr, &mut pcm);

        let analysis = analyze_mono_samples(&pcm, sr);
        assert!(
            analysis
                .notes
                .iter()
                .any(|n| n.midi == 69 && n.duration_s >= 0.8),
            "expected sustained A4 (MIDI 69), got {:?}",
            analysis.notes
        );
    }

    #[test]
    fn detects_c_major_and_a_minor_chord_progression() {
        let sr = 44_100u32;
        let mut pcm = Vec::new();
        // Canonical I-vi-IV-V in C major: C -> Am -> F -> G
        synth_chord_segment(&[60, 64, 67], 1.4, sr, &mut pcm);
        synth_chord_segment(&[57, 60, 64], 1.4, sr, &mut pcm);
        synth_chord_segment(&[53, 57, 60], 1.4, sr, &mut pcm);
        synth_chord_segment(&[55, 59, 62], 1.4, sr, &mut pcm);

        let analysis = analyze_mono_samples(&pcm, sr);
        let symbols: Vec<String> = analysis.chords.iter().map(DetectedChord::symbol).collect();
        assert!(
            symbols.iter().any(|s| s == "C"),
            "expected C major in {symbols:?}"
        );
        assert!(
            symbols.iter().any(|s| s == "Am"),
            "expected A minor in {symbols:?}"
        );
        assert!(
            symbols.iter().any(|s| s == "F"),
            "expected F major in {symbols:?}"
        );
        assert!(
            symbols.iter().any(|s| s == "G"),
            "expected G major in {symbols:?}"
        );
        // Overall key should resolve to C Major or A Minor.
        assert!(
            (analysis.key.root == 0 && analysis.key.mode == KeyMode::Major)
                || (analysis.key.root == 9 && analysis.key.mode == KeyMode::Minor),
            "expected C Major or A Minor, got {}",
            analysis.key.label()
        );
    }

    #[test]
    fn distinguishes_seventh_chords_from_triads() {
        let sr = 44_100u32;
        let mut pcm = Vec::new();
        // G7 (G3, B3, D4, F4) -> Cmaj7 (C4, E4, G4, B4)
        synth_chord_segment(&[55, 59, 62, 65], 1.5, sr, &mut pcm);
        synth_chord_segment(&[60, 64, 67, 71], 1.5, sr, &mut pcm);

        let analysis = analyze_mono_samples(&pcm, sr);
        let symbols: Vec<String> = analysis.chords.iter().map(DetectedChord::symbol).collect();
        assert!(
            symbols.iter().any(|s| s == "G7"),
            "expected G7 in {symbols:?}"
        );
        assert!(
            symbols.iter().any(|s| s == "Cmaj7"),
            "expected Cmaj7 in {symbols:?}"
        );
    }

    #[test]
    fn detects_bpm_from_periodic_pulses() {
        let sr = 22_050u32;
        let dur_s = 6.0_f32;
        let total = (dur_s * sr as f32) as usize;
        let beat_period = 0.5_f32; // 120 BPM
        let mut pcm = vec![0.0_f32; total];
        for (i, sample) in pcm.iter_mut().enumerate() {
            let t = i as f32 / sr as f32;
            let phase = t % beat_period;
            if phase < 0.08 {
                let env = (-phase / 0.025).exp();
                *sample = env * (TAU * 110.0 * t).sin();
            }
        }
        let analysis = analyze_mono_samples(&pcm, sr);
        assert!(
            (analysis.bpm - 120.0).abs() <= 8.0,
            "expected ~120 BPM, got {}",
            analysis.bpm
        );
    }
}
