//! What both apps show of an analysis the same way.

use std::collections::HashSet;

use spectrum::harmony::{HarmonyAnalysis, InstrumentClass, MAX_MIDI_NOTE, MIN_MIDI_NOTE};

/// Distinct, colour-blind-friendly piano-roll colours per instrument
/// (Okabe–Ito for the common classes, extended for the rest).
pub fn instrument_rgb(class: InstrumentClass) -> u32 {
    match class {
        InstrumentClass::AcousticPiano => 0x0072B2,
        InstrumentClass::ElectricPiano => 0x56B4E9,
        InstrumentClass::GuitarClean => 0x009E73,
        InstrumentClass::GuitarDistortion => 0xD55E00,
        InstrumentClass::Bass => 0xE69F00,
        InstrumentClass::Organ => 0xC9B400,
        InstrumentClass::Strings => 0xCC79A7,
        InstrumentClass::Brass => 0xB8860B,
        InstrumentClass::Reed => 0x8C564B,
        InstrumentClass::Drums => 0x8E8E8E,
        InstrumentClass::Pipe => 0x17BECF,
        InstrumentClass::ChromaticPercussion => 0x9AAB1F,
        InstrumentClass::SynthLead => 0xE377C2,
        InstrumentClass::SynthPad => 0x9467BD,
        InstrumentClass::Vocal => 0xFF6F61,
        InstrumentClass::Other => 0x7F7F7F,
    }
}

/// Pitch range shown in the roll: the fixed analyzer range in Fast Mode, else the
/// range of the visible pitched notes (at least two octaves).
pub fn roll_pitch_range(analysis: &HarmonyAnalysis, hidden: &HashSet<InstrumentClass>) -> (u8, u8) {
    if analysis.instruments.is_empty() {
        return (MIN_MIDI_NOTE, MAX_MIDI_NOTE);
    }
    let (lo, hi) = analysis
        .instruments
        .iter()
        .filter(|t| !t.is_drum && !hidden.contains(&t.class))
        .flat_map(|t| t.notes.iter().map(|n| n.midi))
        .fold((u8::MAX, 0u8), |(lo, hi), m| (lo.min(m), hi.max(m)));
    if lo > hi {
        return (MIN_MIDI_NOTE, MAX_MIDI_NOTE);
    }
    let (mut lo, mut hi) = (lo.saturating_sub(2), hi.saturating_add(2).min(127));
    while hi - lo < 24 {
        lo = lo.saturating_sub(1);
        hi = (hi + 1).min(127);
    }
    (lo, hi)
}

/// `01:23.4`, for the moment of a chord.
pub fn format_timestamp(secs: f32) -> String {
    let total = secs.max(0.0);
    let mins = (total / 60.0).floor() as u32;
    let rem = total - (mins as f32 * 60.0);
    format!("{mins:02}:{rem:04.1}")
}

/// `1:23`, for a length.
pub fn format_duration_short(secs: f32) -> String {
    let total = secs.max(0.0).round() as u32;
    let mins = total / 60;
    let rem = total % 60;
    format!("{mins}:{rem:02}")
}
