//! The YourMT3+ event vocabulary (`mc13_full_plus_256`, checkpoint
//! `mc13_256_g4_all_v7_mt3f_sqr_rms_moe_wf4_n8k2_silu_rope_rp_b36_nops`) and its
//! program → instrument-class table, as static lookup tables.
//!
//! Token layout (596 ids):
//!
//! | ids        | event                               |
//! |------------|-------------------------------------|
//! | 0          | PAD                                 |
//! | 1          | EOS                                 |
//! | 2          | UNK                                 |
//! | 3..=208    | shift 0..=205 (10 ms ticks)         |
//! | 209..=336  | pitch 0..=127                       |
//! | 337..=338  | velocity 0 (note off), 1 (note on)  |
//! | 339        | tie (ends the tie section)          |
//! | 340..=467  | program 0..=127                     |
//! | 468..=595  | drum 0..=127                        |

use spectrum::harmony::InstrumentClass;

/// Number of token ids the decoder emits.
pub const VOCAB_SIZE: usize = 596;
pub const PAD: i64 = 0;
pub const EOS: i64 = 1;
pub const UNK: i64 = 2;
/// Shift tokens count time from the segment start in `1 / TICKS_PER_SECOND` steps.
pub const TICKS_PER_SECOND: u32 = 100;

const SHIFT_BASE: usize = 3;
const SHIFT_STEPS: usize = 206;
const PITCH_BASE: usize = SHIFT_BASE + SHIFT_STEPS;
const VELOCITY_BASE: usize = PITCH_BASE + 128;
const TIE: usize = VELOCITY_BASE + 2;
const PROGRAM_BASE: usize = TIE + 1;
const DRUM_BASE: usize = PROGRAM_BASE + 128;

/// One decoded vocabulary entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Event {
    Pad,
    Eos,
    Unk,
    /// Absolute time from the segment start, in 10 ms ticks.
    Shift(u8),
    Pitch(u8),
    /// `0` = note off, `1` = note on.
    Velocity(u8),
    Tie,
    Program(u8),
    Drum(u8),
}

impl Event {
    /// The vocabulary's own `(type, value)` naming, as in the export's `vocab.json`.
    pub fn kind_and_value(self) -> (&'static str, u8) {
        match self {
            Event::Pad => ("PAD", 0),
            Event::Eos => ("EOS", 0),
            Event::Unk => ("UNK", 0),
            Event::Shift(v) => ("shift", v),
            Event::Pitch(v) => ("pitch", v),
            Event::Velocity(v) => ("velocity", v),
            Event::Tie => ("tie", 0),
            Event::Program(v) => ("program", v),
            Event::Drum(v) => ("drum", v),
        }
    }
}

const fn event_for(id: usize) -> Event {
    if id == 0 {
        Event::Pad
    } else if id == 1 {
        Event::Eos
    } else if id == 2 {
        Event::Unk
    } else if id < PITCH_BASE {
        Event::Shift((id - SHIFT_BASE) as u8)
    } else if id < VELOCITY_BASE {
        Event::Pitch((id - PITCH_BASE) as u8)
    } else if id < TIE {
        Event::Velocity((id - VELOCITY_BASE) as u8)
    } else if id == TIE {
        Event::Tie
    } else if id < DRUM_BASE {
        Event::Program((id - PROGRAM_BASE) as u8)
    } else {
        Event::Drum((id - DRUM_BASE) as u8)
    }
}

const fn build_events() -> [Event; VOCAB_SIZE] {
    let mut table = [Event::Pad; VOCAB_SIZE];
    let mut id = 0;
    while id < VOCAB_SIZE {
        table[id] = event_for(id);
        id += 1;
    }
    table
}

/// Every token id's event, indexed by id.
pub static EVENTS: [Event; VOCAB_SIZE] = build_events();

/// The event for a decoder token, or `None` for an id outside the vocabulary.
pub fn event(token: i64) -> Option<Event> {
    usize::try_from(token)
        .ok()
        .and_then(|id| EVENTS.get(id))
        .copied()
}

const fn class_for_program(program: usize) -> InstrumentClass {
    match program {
        0 | 1 | 3 | 6 | 7 => InstrumentClass::AcousticPiano,
        2 | 4 | 5 => InstrumentClass::ElectricPiano,
        8..=15 => InstrumentClass::ChromaticPercussion,
        16..=23 => InstrumentClass::Organ,
        24..=27 => InstrumentClass::GuitarClean,
        28..=31 => InstrumentClass::GuitarDistortion,
        32..=39 => InstrumentClass::Bass,
        40..=55 => InstrumentClass::Strings,
        56..=63 => InstrumentClass::Brass,
        64..=71 => InstrumentClass::Reed,
        72..=79 => InstrumentClass::Pipe,
        80..=87 => InstrumentClass::SynthLead,
        88..=95 => InstrumentClass::SynthPad,
        // YourMT3+ uses 100 / 101 for singing voice (solo / chorus).
        100 | 101 => InstrumentClass::Vocal,
        _ => InstrumentClass::Other,
    }
}

const fn build_program_classes() -> [InstrumentClass; 128] {
    let mut table = [InstrumentClass::Other; 128];
    let mut program = 0;
    while program < 128 {
        table[program] = class_for_program(program);
        program += 1;
    }
    table
}

/// Instrument class of every YourMT3+ program token value (`0..=127`).
pub static PROGRAM_CLASS: [InstrumentClass; 128] = build_program_classes();

/// Instrument class of a program token value.
pub fn program_class(program: u8) -> InstrumentClass {
    PROGRAM_CLASS[usize::from(program & 0x7F)]
}

#[cfg(test)]
mod tests {
    use super::*;

    const REFERENCE_VOCAB: &str = "/tmp/pawse-midi-bench/yourmt3-onnx/vocab.json";

    #[test]
    fn layout_boundaries() {
        assert_eq!(DRUM_BASE + 128, VOCAB_SIZE);
        assert_eq!(event(0), Some(Event::Pad));
        assert_eq!(event(EOS), Some(Event::Eos));
        assert_eq!(event(UNK), Some(Event::Unk));
        assert_eq!(event(3), Some(Event::Shift(0)));
        assert_eq!(event(208), Some(Event::Shift(205)));
        assert_eq!(event(209), Some(Event::Pitch(0)));
        assert_eq!(event(336), Some(Event::Pitch(127)));
        assert_eq!(event(337), Some(Event::Velocity(0)));
        assert_eq!(event(338), Some(Event::Velocity(1)));
        assert_eq!(event(339), Some(Event::Tie));
        assert_eq!(event(340), Some(Event::Program(0)));
        assert_eq!(event(467), Some(Event::Program(127)));
        assert_eq!(event(468), Some(Event::Drum(0)));
        assert_eq!(event(595), Some(Event::Drum(127)));
        assert_eq!(event(596), None);
        assert_eq!(event(-1), None);
    }

    #[test]
    fn program_classes_cover_the_model_family_heads() {
        use InstrumentClass::*;
        for (program, class) in [
            (0, AcousticPiano),
            (2, ElectricPiano),
            (4, ElectricPiano),
            (8, ChromaticPercussion),
            (16, Organ),
            (24, GuitarClean),
            (27, GuitarClean),
            (29, GuitarDistortion),
            (30, GuitarDistortion),
            (33, Bass),
            (48, Strings),
            (52, Strings),
            (56, Brass),
            (64, Reed),
            (72, Pipe),
            (80, SynthLead),
            (88, SynthPad),
            (100, Vocal),
            (101, Vocal),
            (96, Other),
            (127, Other),
        ] {
            assert_eq!(program_class(program), class, "program {program}");
        }
    }

    fn reference() -> Option<serde_json::Value> {
        let text = std::fs::read_to_string(REFERENCE_VOCAB).ok()?;
        Some(serde_json::from_str(&text).expect("vocab.json parses"))
    }

    /// Checks all 596 ids and the program table against the export's own vocab.json
    /// when it is on this machine.
    #[test]
    fn every_token_matches_the_exported_vocab_json() {
        let Some(vocab) = reference() else {
            eprintln!("skipping: {REFERENCE_VOCAB} not present");
            return;
        };
        assert_eq!(vocab["vocab_size"].as_u64(), Some(VOCAB_SIZE as u64));
        assert_eq!(vocab["eos"].as_i64(), Some(EOS));
        assert_eq!(vocab["pad"].as_i64(), Some(PAD));
        assert_eq!(vocab["tps"].as_u64(), Some(u64::from(TICKS_PER_SECOND)));
        let events = vocab["events"].as_array().unwrap();
        assert_eq!(events.len(), VOCAB_SIZE);
        for (id, entry) in events.iter().enumerate() {
            let kind = entry[0].as_str().unwrap();
            let value = entry[1].as_u64().unwrap();
            let (want_kind, want_value) = EVENTS[id].kind_and_value();
            assert_eq!(
                (kind, value),
                (want_kind, u64::from(want_value)),
                "token {id}"
            );
        }

        let label = |class: InstrumentClass| match class {
            InstrumentClass::AcousticPiano => "Acoustic Piano",
            InstrumentClass::ElectricPiano => "Electric Piano",
            InstrumentClass::ChromaticPercussion => "Chromatic Percussion",
            InstrumentClass::Organ => "Organ",
            InstrumentClass::GuitarClean => "Guitar (clean)",
            InstrumentClass::GuitarDistortion => "Guitar (distortion)",
            InstrumentClass::Bass => "Bass",
            InstrumentClass::Strings => "Strings",
            InstrumentClass::Brass => "Brass",
            InstrumentClass::Reed => "Reed",
            InstrumentClass::Pipe => "Pipe",
            InstrumentClass::SynthLead => "Synth Lead",
            InstrumentClass::SynthPad => "Synth Pad",
            InstrumentClass::Vocal => "Singing Voice",
            InstrumentClass::Drums | InstrumentClass::Other => "",
        };
        let programs = vocab["programs"].as_object().unwrap();
        for program in 0..128u8 {
            match programs.get(&program.to_string()) {
                Some(entry) => {
                    let name = entry[1].as_str().unwrap();
                    assert!(
                        name.starts_with(label(program_class(program))),
                        "program {program}: vocab says {name}, table says {:?}",
                        program_class(program)
                    );
                    assert_ne!(label(program_class(program)), "");
                }
                None => assert_eq!(program_class(program), InstrumentClass::Other),
            }
        }
    }
}
