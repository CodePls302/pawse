//! YourMT3+ token rows → notes: a port of the model's multi-channel `event2note`
//! with cross-segment tie stitching.
//!
//! Each ~2 s segment is decoded by 13 parallel channels. Within a channel's row:
//! - an optional *tie section* (everything before the `tie` token) lists the
//!   `(program, pitch)` pairs still sounding from the previous segment;
//! - `shift` sets the absolute time from the segment start (10 ms ticks);
//! - `program` selects the instrument, `velocity` 1/0 switches note on/off for the
//!   following `pitch` tokens, and `drum` emits a percussion onset.
//!
//! Notes that were active at a segment boundary but are not listed in any tie
//! section of the next segment end at that boundary.

use std::collections::{BTreeMap, HashSet};

use spectrum::harmony::{DetectedInstrumentTrack, DetectedNote, InstrumentClass};

use crate::frontend::segment_start_s;
use crate::vocab::{EOS, Event, TICKS_PER_SECOND, event, program_class};

/// Nominal length written for a percussion hit.
pub const DRUM_NOTE_S: f64 = 0.01;
/// Velocity written for every transcribed note (the model only predicts on/off).
pub const NOTE_VELOCITY: u8 = 100;

/// One transcribed note before it is grouped by instrument.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RawNote {
    pub onset_s: f64,
    pub offset_s: f64,
    pub pitch: u8,
    /// The model's program token, or `None` for a drum hit.
    pub program: Option<u8>,
}

impl RawNote {
    pub fn class(&self) -> InstrumentClass {
        self.program.map_or(InstrumentClass::Drums, program_class)
    }
}

/// A row up to (not including) its first EOS after position 0. The decoder may
/// emit EOS as its very first token, which does not end the row.
fn active_tokens(row: &[i64]) -> &[i64] {
    let end = row
        .iter()
        .enumerate()
        .position(|(i, &t)| i >= 1 && t == EOS)
        .unwrap_or(row.len());
    &row[..end]
}

#[derive(Clone, Copy, PartialEq, PartialOrd)]
struct SegmentEvent {
    time_s: f64,
    /// Note-offs (false) sort before note-ons at the same instant.
    on: bool,
    program: u8,
    pitch: u8,
}

/// Decode every segment's 13 token rows (`segments[segment][channel] = tokens`)
/// into notes. Notes still sounding at the end close at `end_s`.
pub fn decode_segments(segments: &[Vec<Vec<i64>>], end_s: f64) -> Vec<RawNote> {
    let mut notes = Vec::new();
    // (program, pitch) -> onset
    let mut active: BTreeMap<(u8, u8), f64> = BTreeMap::new();

    for (index, rows) in segments.iter().enumerate() {
        let start = segment_start_s(index);
        let mut tied: HashSet<(u8, u8)> = HashSet::new();
        let mut events: Vec<SegmentEvent> = Vec::new();

        for row in rows {
            let tokens = active_tokens(row);
            let mut in_tie = tokens.iter().any(|&t| event(t) == Some(Event::Tie));
            let mut program = 0u8;
            let mut note_on = true;
            let mut time_s = start;
            for &token in tokens {
                let Some(ev) = event(token) else { continue };
                match ev {
                    Event::Pad | Event::Eos | Event::Unk => {}
                    Event::Tie => in_tie = false,
                    Event::Program(p) => program = p,
                    Event::Pitch(p) if in_tie => {
                        tied.insert((program, p));
                    }
                    _ if in_tie => {}
                    Event::Shift(ticks) => {
                        time_s = start + f64::from(ticks) / f64::from(TICKS_PER_SECOND);
                    }
                    Event::Velocity(v) => note_on = v > 0,
                    Event::Pitch(pitch) => events.push(SegmentEvent {
                        time_s,
                        on: note_on,
                        program,
                        pitch,
                    }),
                    Event::Drum(pitch) => notes.push(RawNote {
                        onset_s: time_s,
                        offset_s: time_s + DRUM_NOTE_S,
                        pitch,
                        program: None,
                    }),
                }
            }
        }

        // Anything not carried over by a tie ends at the segment boundary.
        active.retain(|&(program, pitch), &mut onset_s| {
            let keep = tied.contains(&(program, pitch));
            if !keep {
                notes.push(RawNote {
                    onset_s,
                    offset_s: start,
                    pitch,
                    program: Some(program),
                });
            }
            keep
        });

        events.sort_by(|a, b| a.time_s.total_cmp(&b.time_s).then(a.on.cmp(&b.on)));
        for ev in events {
            let key = (ev.program, ev.pitch);
            if let Some(onset_s) = active.remove(&key) {
                notes.push(RawNote {
                    onset_s,
                    offset_s: ev.time_s,
                    pitch: ev.pitch,
                    program: Some(ev.program),
                });
            }
            if ev.on {
                active.insert(key, ev.time_s);
            }
        }
    }

    for ((program, pitch), onset_s) in active {
        notes.push(RawNote {
            onset_s,
            offset_s: end_s.max(onset_s),
            pitch,
            program: Some(program),
        });
    }
    deglitch(notes)
}

/// Drop zero-length pitched notes (an onset repeated by a second decoder channel at
/// the same instant) and duplicate drum hits, then sort by onset, pitch.
fn deglitch(mut notes: Vec<RawNote>) -> Vec<RawNote> {
    notes.retain(|n| n.program.is_none() || n.offset_s - n.onset_s > 1e-9);
    notes.sort_by(|a, b| {
        a.onset_s
            .total_cmp(&b.onset_s)
            .then(a.pitch.cmp(&b.pitch))
            .then(a.program.cmp(&b.program))
            .then(b.offset_s.total_cmp(&a.offset_s))
    });
    notes.dedup_by(|b, a| {
        a.program == b.program && a.pitch == b.pitch && (a.onset_s - b.onset_s).abs() < 1e-9
    });
    notes
}

/// Group notes into one track per instrument class (in channel order), plus the
/// flat list of all pitched notes sorted by start, then pitch. Offsets are capped
/// at `duration_s` when it is positive.
pub fn into_tracks(
    notes: &[RawNote],
    duration_s: f64,
) -> (Vec<DetectedInstrumentTrack>, Vec<DetectedNote>) {
    let mut by_class: BTreeMap<InstrumentClass, Vec<DetectedNote>> = BTreeMap::new();
    for n in notes {
        let mut offset = n.offset_s;
        if duration_s > 0.0 {
            offset = offset.min(duration_s);
        }
        let duration = (offset - n.onset_s).max(DRUM_NOTE_S);
        by_class.entry(n.class()).or_default().push(DetectedNote {
            midi: n.pitch.min(127),
            start_s: n.onset_s as f32,
            duration_s: duration as f32,
            velocity: NOTE_VELOCITY,
        });
    }
    let by_start = |a: &DetectedNote, b: &DetectedNote| {
        a.start_s.total_cmp(&b.start_s).then(a.midi.cmp(&b.midi))
    };
    let mut tracks: Vec<DetectedInstrumentTrack> = by_class
        .into_iter()
        .map(|(class, mut notes)| {
            notes.sort_by(by_start);
            DetectedInstrumentTrack::new(class, notes)
        })
        .collect();
    tracks.sort_by_key(|t| (t.midi_channel, t.class));
    let mut flat: Vec<DetectedNote> = tracks
        .iter()
        .filter(|t| !t.is_drum)
        .flat_map(|t| t.notes.iter().cloned())
        .collect();
    flat.sort_by(by_start);
    (tracks, flat)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Token builders.
    fn shift(ticks: u8) -> i64 {
        3 + i64::from(ticks)
    }
    fn pitch(p: u8) -> i64 {
        209 + i64::from(p)
    }
    fn vel(on: bool) -> i64 {
        337 + i64::from(on)
    }
    const TIE: i64 = 339;
    fn program(p: u8) -> i64 {
        340 + i64::from(p)
    }
    fn drum(p: u8) -> i64 {
        468 + i64::from(p)
    }
    /// A row as the decoder returns it: tokens then EOS (and maybe junk after).
    fn row(tokens: &[i64]) -> Vec<i64> {
        let mut r = tokens.to_vec();
        r.push(EOS);
        r.push(pitch(99)); // never read: after EOS
        r
    }
    fn seg_s(i: usize) -> f64 {
        segment_start_s(i)
    }
    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn simultaneous_piano_electric_piano_and_guitar_land_on_their_own_classes() {
        let segment = vec![
            row(&[
                program(0),
                shift(10),
                vel(true),
                pitch(60),
                shift(50),
                vel(false),
                pitch(60),
            ]),
            row(&[
                program(2),
                shift(10),
                vel(true),
                pitch(60),
                pitch(64),
                shift(80),
                vel(false),
                pitch(60),
                pitch(64),
            ]),
            row(&[
                program(24),
                shift(10),
                vel(true),
                pitch(52),
                shift(30),
                vel(false),
                pitch(52),
            ]),
            row(&[program(30), shift(20), vel(true), pitch(40)]),
        ];
        let notes = decode_segments(&[segment], 2.5);
        let (tracks, flat) = into_tracks(&notes, 2.5);
        let classes: Vec<InstrumentClass> = tracks.iter().map(|t| t.class).collect();
        assert_eq!(
            classes,
            [
                InstrumentClass::AcousticPiano,
                InstrumentClass::ElectricPiano,
                InstrumentClass::GuitarClean,
                InstrumentClass::GuitarDistortion
            ]
        );
        let chans: Vec<u8> = tracks.iter().map(|t| t.midi_channel).collect();
        assert_eq!(chans, [0, 1, 2, 3]);
        assert_eq!(tracks[0].notes.len(), 1);
        assert!((tracks[0].notes[0].start_s - 0.1).abs() < 1e-6);
        assert!((tracks[0].notes[0].duration_s - 0.4).abs() < 1e-6);
        assert_eq!(tracks[1].notes.len(), 2);
        assert!((tracks[1].notes[1].duration_s - 0.7).abs() < 1e-6);
        assert!((tracks[2].notes[0].duration_s - 0.2).abs() < 1e-6);
        // The distortion note never ends: it closes at the track end.
        assert!((tracks[3].notes[0].start_s - 0.2).abs() < 1e-6);
        assert!((tracks[3].notes[0].duration_s - 2.3).abs() < 1e-6);
        assert_eq!(flat.len(), 5);
        assert!(
            flat.windows(2)
                .all(|w| (w[0].start_s, w[0].midi) <= (w[1].start_s, w[1].midi))
        );
    }

    #[test]
    fn a_tied_note_continues_across_the_segment_boundary() {
        let s0 = vec![row(&[
            program(0),
            shift(150),
            vel(true),
            pitch(67),
            pitch(72),
        ])];
        // Segment 1 ties only 67; it ends 0.5 s in. 72 is not tied so ends at the boundary.
        let s1 = vec![row(&[
            program(0),
            pitch(67),
            TIE,
            shift(50),
            vel(false),
            pitch(67),
        ])];
        let notes = decode_segments(&[s0, s1], 10.0);
        assert_eq!(notes.len(), 2);
        let n67 = notes.iter().find(|n| n.pitch == 67).unwrap();
        assert!(close(n67.onset_s, 1.5));
        assert!(close(n67.offset_s, seg_s(1) + 0.5));
        let n72 = notes.iter().find(|n| n.pitch == 72).unwrap();
        assert!(close(n72.offset_s, seg_s(1)));
    }

    #[test]
    fn a_tie_needs_the_same_program() {
        let s0 = vec![row(&[program(33), vel(true), pitch(40)])];
        // Tied as program 0 (piano), not bass: the bass note ends at the boundary.
        let s1 = vec![row(&[pitch(40), TIE])];
        let notes = decode_segments(&[s0, s1], 10.0);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].program, Some(33));
        assert!(close(notes[0].offset_s, seg_s(1)));
    }

    #[test]
    fn ties_chain_over_several_segments_and_close_at_the_end() {
        let s0 = vec![row(&[program(48), shift(5), vel(true), pitch(55)])];
        let s1 = vec![row(&[program(48), pitch(55), TIE])];
        let s2 = vec![row(&[program(48), pitch(55), TIE])];
        let notes = decode_segments(&[s0, s1, s2], 6.0);
        assert_eq!(notes.len(), 1);
        assert!(close(notes[0].onset_s, 0.05));
        assert!(close(notes[0].offset_s, 6.0));
        let (tracks, _) = into_tracks(&notes, 5.5);
        assert_eq!(tracks[0].class, InstrumentClass::Strings);
        assert!(
            (tracks[0].notes[0].duration_s - 5.45).abs() < 1e-5,
            "capped at the audio end"
        );
    }

    #[test]
    fn tie_section_shifts_and_velocities_are_ignored() {
        // A shift / velocity inside the tie section must not move or switch later notes.
        let s0 = vec![row(&[program(0), vel(true), pitch(60)])];
        let s1 = vec![row(&[
            program(0),
            shift(100),
            vel(false),
            pitch(60),
            TIE,
            pitch(62),
        ])];
        let notes = decode_segments(&[s0, s1], 10.0);
        let n62 = notes.iter().find(|n| n.pitch == 62).unwrap();
        assert!(
            close(n62.onset_s, seg_s(1)),
            "time restarts at the segment start"
        );
        assert!(close(n62.offset_s, 10.0), "velocity is still on");
        let n60 = notes.iter().find(|n| n.pitch == 60).unwrap();
        assert!(close(n60.offset_s, 10.0), "60 was tied, so it carries on");
    }

    #[test]
    fn velocity_zero_closes_and_a_repeated_onset_retriggers() {
        let s0 = vec![row(&[
            program(0),
            shift(10),
            vel(true),
            pitch(60),
            shift(20),
            pitch(60), // re-onset without an off: closes the first note
            shift(40),
            vel(false),
            pitch(60),
            pitch(61), // off for a note that is not sounding: ignored
        ])];
        let notes = decode_segments(&[s0], 3.0);
        assert_eq!(notes.len(), 2);
        assert!(close(notes[0].onset_s, 0.1) && close(notes[0].offset_s, 0.2));
        assert!(close(notes[1].onset_s, 0.2) && close(notes[1].offset_s, 0.4));
    }

    #[test]
    fn off_before_on_at_the_same_instant() {
        // Channel order puts the on first; sorting must still close before reopening.
        let s0 = vec![
            row(&[program(0), shift(10), vel(true), pitch(60)]),
            row(&[program(0), shift(30), vel(true), pitch(60)]),
            row(&[program(0), shift(30), vel(false), pitch(60)]),
        ];
        let notes = decode_segments(&[s0], 1.0);
        assert_eq!(notes.len(), 2);
        assert!(close(notes[0].offset_s, 0.3));
        assert!(close(notes[1].onset_s, 0.3) && close(notes[1].offset_s, 1.0));
    }

    #[test]
    fn duplicate_onsets_from_two_channels_make_one_note() {
        let s0 = vec![
            row(&[
                program(0),
                shift(10),
                vel(true),
                pitch(60),
                shift(60),
                vel(false),
                pitch(60),
            ]),
            row(&[program(0), shift(10), vel(true), pitch(60)]),
        ];
        let notes = decode_segments(&[s0], 2.0);
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(close(notes[0].onset_s, 0.1) && close(notes[0].offset_s, 0.6));
    }

    #[test]
    fn drums_go_to_the_percussion_track_once() {
        let s0 = vec![
            row(&[shift(0), drum(36), shift(50), drum(38), drum(42)]),
            row(&[shift(50), drum(38)]), // duplicate snare from another channel
        ];
        let s1 = vec![row(&[TIE, shift(25), drum(36)])];
        let notes = decode_segments(&[s0, s1], 5.0);
        let (tracks, flat) = into_tracks(&notes, 5.0);
        assert_eq!(tracks.len(), 1);
        let drums = &tracks[0];
        assert_eq!(drums.class, InstrumentClass::Drums);
        assert!(drums.is_drum);
        assert_eq!(drums.midi_channel, 9);
        let keys: Vec<u8> = drums.notes.iter().map(|n| n.midi).collect();
        assert_eq!(keys, [36, 38, 42, 36]);
        assert!((drums.notes[3].start_s as f64 - (seg_s(1) + 0.25)).abs() < 1e-5);
        assert!(flat.is_empty(), "drums are not pitched notes");
    }

    #[test]
    fn an_eos_in_first_position_does_not_end_the_row() {
        let s0 = vec![vec![EOS, program(0), vel(true), pitch(60), EOS]];
        let notes = decode_segments(&[s0], 1.0);
        assert_eq!(notes.len(), 1);
    }

    #[test]
    fn out_of_vocabulary_tokens_are_skipped() {
        let s0 = vec![row(&[9999, -4, program(0), vel(true), pitch(60)])];
        assert_eq!(decode_segments(&[s0], 1.0).len(), 1);
    }
}
