//! Standard MIDI File (SMF Format 1) `.mid` encoder for [`HarmonyAnalysis`].
//!
//! Writes a compliant Format 1 multi-track `.mid` byte stream containing:
//! - Track 0: Track Name, Time Signature (4/4), Set Tempo (`FF 51 03`), Key
//!   Signature (`FF 59 02`), End of Track (`FF 2F 00`).
//! - Optional Chords track.
//! - Notes: either one track per transcribed instrument (each on its own MIDI
//!   channel with its General MIDI program, drums on channel 9), or — when the
//!   analysis has no per-instrument transcription — a single Notes / Melody track.
//!
//! Channel layout:
//! - Without instruments (legacy layout): Chords on channel 0, Notes on channel 1.
//! - With instruments: each class on [`InstrumentClass::midi_channel`]; Chords on
//!   channel 15, or on the highest channel no exported instrument uses.

use crate::harmony::{
    DetectedChord, DetectedInstrumentTrack, DetectedKey, DetectedNote, GM_DRUM_CHANNEL,
    HarmonyAnalysis, InstrumentClass, KeyMode,
};

/// Default MIDI resolution (ticks per quarter note).
pub const DEFAULT_TPQ: u16 = 480;

/// Program of the legacy Notes track: Electric Piano 1.
const LEGACY_NOTES_PROGRAM: u8 = 4;
const LEGACY_CHORDS_CHANNEL: u8 = 0;
const LEGACY_NOTES_CHANNEL: u8 = 1;
/// Preferred Chords channel when instrument tracks are present.
const INSTRUMENT_CHORDS_CHANNEL: u8 = 15;

/// Options controlling what gets written into the exported `.mid` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MidiExportOptions {
    pub include_chords: bool,
    /// Write notes: the per-instrument tracks when the analysis has them,
    /// otherwise the single Notes / Melody track.
    pub include_notes: bool,
    /// Which instrument tracks to write. `None` writes every detected instrument;
    /// `Some(classes)` writes only those classes. Ignored when the analysis has no
    /// per-instrument transcription (the flat `notes` are written instead).
    pub include_instruments: Option<Vec<InstrumentClass>>,
    /// Snap event start times and durations to the nearest 1/16th-note grid.
    pub quantize: bool,
    pub ticks_per_quarter: u16,
}

impl Default for MidiExportOptions {
    fn default() -> Self {
        Self {
            include_chords: true,
            include_notes: true,
            include_instruments: None,
            quantize: false,
            ticks_per_quarter: DEFAULT_TPQ,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MidiNoteEvent {
    tick: u32,
    /// `false` = Note Off (ordered before Note On at equal ticks to prevent stuck notes).
    is_on: bool,
    channel: u8,
    note: u8,
    velocity: u8,
}

/// Instrument tracks `options` selects for export, in channel order, skipping empty ones.
pub fn exported_instruments<'a>(
    analysis: &'a HarmonyAnalysis,
    options: &MidiExportOptions,
) -> Vec<&'a DetectedInstrumentTrack> {
    let mut tracks: Vec<&DetectedInstrumentTrack> = analysis
        .instruments
        .iter()
        .filter(|t| !t.notes.is_empty())
        .filter(|t| {
            options
                .include_instruments
                .as_ref()
                .is_none_or(|only| only.contains(&t.class))
        })
        .collect();
    tracks.sort_by_key(|t| (t.midi_channel, t.class));
    tracks
}

/// The channel the Chords track uses: 15, or the highest channel (never the drum
/// channel) that no exported instrument track occupies.
fn chords_channel(instruments: &[&DetectedInstrumentTrack]) -> u8 {
    let used = |ch: u8| instruments.iter().any(|t| t.midi_channel & 0x0F == ch);
    std::iter::once(INSTRUMENT_CHORDS_CHANNEL)
        .chain((0..INSTRUMENT_CHORDS_CHANNEL).rev())
        .find(|&ch| ch != GM_DRUM_CHANNEL && !used(ch))
        .unwrap_or(INSTRUMENT_CHORDS_CHANNEL)
}

/// Encode `analysis` into a valid Standard MIDI File (SMF Format 1) `.mid` byte buffer.
pub fn encode_smf(analysis: &HarmonyAnalysis, title: &str, options: MidiExportOptions) -> Vec<u8> {
    let tpq = options.ticks_per_quarter.clamp(24, 960);
    let bpm = if analysis.bpm.is_finite() && analysis.bpm >= 20.0 {
        analysis.bpm.clamp(20.0, 300.0)
    } else {
        120.0
    };
    let us_per_quarter = (60_000_000.0_f64 / f64::from(bpm)).round() as u32;
    let ticks_per_sec = f64::from(tpq) * f64::from(bpm) / 60.0;
    let grid = options.quantize.then_some((u32::from(tpq) / 4).max(1));

    let per_instrument = !analysis.instruments.is_empty();
    let instruments = if per_instrument && options.include_notes {
        exported_instruments(analysis, &options)
    } else {
        Vec::new()
    };

    let mut tracks: Vec<Vec<u8>> = Vec::with_capacity(3 + instruments.len());
    tracks.push(build_tempo_track(title, us_per_quarter, analysis.key));

    if options.include_chords {
        let channel = if per_instrument {
            chords_channel(&instruments)
        } else {
            LEGACY_CHORDS_CHANNEL
        };
        tracks.push(build_chords_track(
            &analysis.chords,
            ticks_per_sec,
            grid,
            channel,
        ));
    }
    if options.include_notes {
        if per_instrument {
            for track in instruments {
                tracks.push(build_instrument_track(track, ticks_per_sec, grid));
            }
        } else {
            let mut events =
                note_events(&analysis.notes, LEGACY_NOTES_CHANNEL, ticks_per_sec, grid);
            tracks.push(encode_note_track(
                "Notes",
                LEGACY_NOTES_CHANNEL,
                Some(LEGACY_NOTES_PROGRAM),
                &mut events,
            ));
        }
    }

    let mut out = Vec::with_capacity(14 + tracks.iter().map(|t| 8 + t.len()).sum::<usize>());
    // MThd header chunk
    out.extend_from_slice(b"MThd");
    out.extend_from_slice(&6u32.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes()); // Format 1 (multi-track synchronous)
    out.extend_from_slice(&(tracks.len() as u16).to_be_bytes());
    out.extend_from_slice(&tpq.to_be_bytes());

    for track_data in tracks {
        out.extend_from_slice(b"MTrk");
        out.extend_from_slice(&(track_data.len() as u32).to_be_bytes());
        out.extend_from_slice(&track_data);
    }
    out
}

/// Encode a 28-bit MIDI Variable-Length Quantity (VLQ) into `out`.
pub fn push_vlq(mut value: u32, out: &mut Vec<u8>) {
    let mut buf = [0u8; 5];
    let mut len = 0usize;
    buf[0] = (value & 0x7F) as u8;
    len += 1;
    value >>= 7;
    while value > 0 {
        buf[len] = ((value & 0x7F) as u8) | 0x80;
        len += 1;
        value >>= 7;
    }
    for i in (0..len).rev() {
        out.push(buf[i]);
    }
}

fn push_meta(delta: u32, meta_type: u8, payload: &[u8], out: &mut Vec<u8>) {
    push_vlq(delta, out);
    out.push(0xFF);
    out.push(meta_type);
    push_vlq(payload.len() as u32, out);
    out.extend_from_slice(payload);
}

fn build_tempo_track(title: &str, us_per_quarter: u32, key: DetectedKey) -> Vec<u8> {
    let mut data = Vec::new();
    let safe_title = if title.trim().is_empty() {
        "Pawse Export"
    } else {
        title.trim()
    };
    push_meta(0, 0x03, safe_title.as_bytes(), &mut data);
    // 4/4 time signature: nn=4, dd=2 (2^2=4), cc=24 clocks/click, bb=8 32nd-notes/quarter
    push_meta(0, 0x58, &[4, 2, 24, 8], &mut data);
    // Set Tempo: 3-byte big-endian microseconds per quarter note
    let tempo_bytes = [
        ((us_per_quarter >> 16) & 0xFF) as u8,
        ((us_per_quarter >> 8) & 0xFF) as u8,
        (us_per_quarter & 0xFF) as u8,
    ];
    push_meta(0, 0x51, &tempo_bytes, &mut data);
    // Key Signature (sf = -7..+7 sharps/flats, mi = 0 major / 1 minor)
    let (sf, mi) = key_signature_bytes(key);
    push_meta(0, 0x59, &[sf as u8, mi], &mut data);
    // End of Track
    push_meta(0, 0x2F, &[], &mut data);
    data
}

fn key_signature_bytes(key: DetectedKey) -> (i8, u8) {
    let pc = key.root % 12;
    match key.mode {
        KeyMode::Major => {
            // Circle of fifths sharps/flats for C, C#, D, Eb, E, F, F#, G, Ab, A, Bb, B
            const SF: [i8; 12] = [0, -5, 2, -3, 4, -1, 6, 1, -4, 3, -2, 5];
            (SF[pc as usize], 0)
        }
        KeyMode::Minor => {
            // Relative major is +3 semitones.
            const SF: [i8; 12] = [-3, 4, -1, 6, 1, -4, 3, -2, 5, 0, -5, 2];
            (SF[pc as usize], 1)
        }
    }
}

fn secs_to_tick(secs: f32, ticks_per_sec: f64, grid: Option<u32>) -> u32 {
    let raw = (f64::from(secs.max(0.0)) * ticks_per_sec).round() as u32;
    match grid {
        Some(step) if step > 0 => ((raw + step / 2) / step) * step,
        _ => raw,
    }
}

fn build_chords_track(
    chords: &[DetectedChord],
    ticks_per_sec: f64,
    grid: Option<u32>,
    channel: u8,
) -> Vec<u8> {
    let min_ticks = grid.unwrap_or(12);
    let mut events = Vec::with_capacity(chords.len() * 8);
    for chord in chords {
        let start = secs_to_tick(chord.start_s, ticks_per_sec, grid);
        let end = secs_to_tick(chord.start_s + chord.duration_s, ticks_per_sec, grid)
            .max(start.saturating_add(min_ticks));
        let vel = (62.0 + chord.confidence.clamp(0.0, 1.0) * 32.0).round() as u8;
        for &note in &chord.midi_notes {
            let n = note.min(127);
            events.push(MidiNoteEvent {
                tick: start,
                is_on: true,
                channel,
                note: n,
                velocity: vel,
            });
            events.push(MidiNoteEvent {
                tick: end,
                is_on: false,
                channel,
                note: n,
                velocity: 0,
            });
        }
    }
    encode_note_track("Chords", channel, Some(0), &mut events)
}

/// Note On/Off pairs for `notes` on `channel`. Overlapping notes of the same key are
/// trimmed so each Note Off closes exactly the Note On before it, and notes that
/// quantize onto an already-sounding onset of the same key are merged.
fn note_events(
    notes: &[DetectedNote],
    channel: u8,
    ticks_per_sec: f64,
    grid: Option<u32>,
) -> Vec<MidiNoteEvent> {
    let min_ticks = grid.unwrap_or(10);
    let mut spans: Vec<(u8, u32, u32, u8)> = notes
        .iter()
        .map(|note| {
            let start = secs_to_tick(note.start_s, ticks_per_sec, grid);
            let end = secs_to_tick(note.start_s + note.duration_s.max(0.0), ticks_per_sec, grid)
                .max(start.saturating_add(min_ticks));
            (note.midi.min(127), start, end, note.velocity.clamp(1, 127))
        })
        .collect();
    spans.sort_unstable_by_key(|&(key, start, end, _)| (key, start, std::cmp::Reverse(end)));

    let mut events = Vec::with_capacity(spans.len() * 2);
    let mut ix = 0;
    while ix < spans.len() {
        let (key, start, mut end, velocity) = spans[ix];
        ix += 1;
        // Same key, same onset: one note, as long as the longest.
        while ix < spans.len() && spans[ix].0 == key && spans[ix].1 == start {
            end = end.max(spans[ix].2);
            ix += 1;
        }
        if let Some(&(next_key, next_start, _, _)) = spans.get(ix)
            && next_key == key
        {
            end = end.min(next_start);
        }
        events.push(MidiNoteEvent {
            tick: start,
            is_on: true,
            channel,
            note: key,
            velocity,
        });
        events.push(MidiNoteEvent {
            tick: end,
            is_on: false,
            channel,
            note: key,
            velocity: 0,
        });
    }
    events
}

fn build_instrument_track(
    track: &DetectedInstrumentTrack,
    ticks_per_sec: f64,
    grid: Option<u32>,
) -> Vec<u8> {
    let channel = track.midi_channel & 0x0F;
    let is_drum = track.is_drum || channel == GM_DRUM_CHANNEL;
    let mut events = note_events(&track.notes, channel, ticks_per_sec, grid);
    encode_note_track(
        track.class.label(),
        channel,
        (!is_drum).then_some(track.gm_program),
        &mut events,
    )
}

fn encode_note_track(
    track_name: &str,
    channel: u8,
    program: Option<u8>,
    events: &mut [MidiNoteEvent],
) -> Vec<u8> {
    // Sort strictly monotonically by tick, ordering Note Off before Note On on equal ticks.
    events.sort_by_key(|e| (e.tick, e.is_on, e.note));

    let mut data = Vec::with_capacity(events.len() * 5 + 32);
    push_meta(0, 0x03, track_name.as_bytes(), &mut data);
    // Program Change (0xCn <program>); the GM percussion channel takes none.
    if let Some(program) = program {
        push_vlq(0, &mut data);
        data.push(0xC0 | (channel & 0x0F));
        data.push(program & 0x7F);
    }

    let mut prev_tick = 0u32;
    for ev in events.iter() {
        let delta = ev.tick.saturating_sub(prev_tick);
        prev_tick = ev.tick;
        push_vlq(delta, &mut data);
        let status = if ev.is_on {
            0x90 | (ev.channel & 0x0F)
        } else {
            0x80 | (ev.channel & 0x0F)
        };
        data.push(status);
        data.push(ev.note & 0x7F);
        data.push(ev.velocity & 0x7F);
    }

    push_meta(0, 0x2F, &[], &mut data);
    data
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harmony::{ChordQuality, TranscriptionEngine, chord_voicing};

    fn read_vlq(bytes: &[u8], pos: &mut usize) -> u32 {
        let mut val = 0u32;
        loop {
            let b = bytes[*pos];
            *pos += 1;
            val = (val << 7) | u32::from(b & 0x7F);
            if b & 0x80 == 0 {
                return val;
            }
        }
    }

    #[test]
    fn vlq_encoding_matches_smf_specification() {
        for (val, expected) in [
            (0u32, vec![0x00]),
            (0x40, vec![0x40]),
            (0x7F, vec![0x7F]),
            (0x80, vec![0x81, 0x00]),
            (0x2000, vec![0xC0, 0x00]),
            (0x3FFF, vec![0xFF, 0x7F]),
            (0x10_0000, vec![0xC0, 0x80, 0x00]),
        ] {
            let mut out = Vec::new();
            push_vlq(val, &mut out);
            assert_eq!(out, expected, "VLQ mismatch for {val:#x}");
            let mut pos = 0;
            assert_eq!(read_vlq(&out, &mut pos), val);
            assert_eq!(pos, out.len());
        }
    }

    #[test]
    fn smf_format_1_has_valid_chunks_tempo_paired_notes_and_end_of_track() {
        let analysis = HarmonyAnalysis {
            duration_s: 4.0,
            bpm: 120.0,
            key: DetectedKey {
                root: 0,
                mode: KeyMode::Major,
                confidence: 0.9,
            },
            chords: vec![
                DetectedChord {
                    root: 0,
                    quality: ChordQuality::Major,
                    start_s: 0.0,
                    duration_s: 2.0,
                    confidence: 0.9,
                    midi_notes: chord_voicing(0, ChordQuality::Major),
                },
                DetectedChord {
                    root: 7,
                    quality: ChordQuality::Dominant7,
                    start_s: 2.0,
                    duration_s: 2.0,
                    confidence: 0.85,
                    midi_notes: chord_voicing(7, ChordQuality::Dominant7),
                },
            ],
            notes: vec![
                DetectedNote {
                    midi: 60,
                    start_s: 0.12,
                    duration_s: 0.48,
                    velocity: 96,
                },
                DetectedNote {
                    midi: 64,
                    start_s: 0.63,
                    duration_s: 0.5,
                    velocity: 100,
                },
            ],
            instruments: Vec::new(),
            engine: TranscriptionEngine::FastHarmonyOnly,
        };

        let bytes = encode_smf(
            &analysis,
            "Test Song",
            MidiExportOptions {
                include_chords: true,
                include_notes: true,
                include_instruments: None,
                quantize: true,
                ticks_per_quarter: 480,
            },
        );

        // Parse MThd header
        assert_eq!(&bytes[0..4], b"MThd");
        assert_eq!(u32::from_be_bytes(bytes[4..8].try_into().unwrap()), 6);
        assert_eq!(u16::from_be_bytes(bytes[8..10].try_into().unwrap()), 1);
        assert_eq!(u16::from_be_bytes(bytes[10..12].try_into().unwrap()), 3);
        assert_eq!(u16::from_be_bytes(bytes[12..14].try_into().unwrap()), 480);

        let mut cursor = 14usize;
        let mut seen_tempo = false;
        let mut track_count = 0usize;

        while cursor < bytes.len() {
            assert_eq!(&bytes[cursor..cursor + 4], b"MTrk");
            let len =
                u32::from_be_bytes(bytes[cursor + 4..cursor + 8].try_into().unwrap()) as usize;
            cursor += 8;
            let track = &bytes[cursor..cursor + len];
            cursor += len;
            track_count += 1;

            // Walk every event in the track verifying VLQ, monotonic ticks, Note On/Off pairing, and EOT.
            let mut pos = 0usize;
            let mut abs_tick = 0u32;
            let mut active_notes = [0i32; 128];
            let mut saw_eot = false;
            let grid_step = 480u32 / 4; // 120 ticks (1/16th note)

            while pos < track.len() {
                let delta = read_vlq(track, &mut pos);
                abs_tick += delta;
                let status = track[pos];
                pos += 1;
                if status == 0xFF {
                    let meta = track[pos];
                    pos += 1;
                    let mlen = read_vlq(track, &mut pos) as usize;
                    let payload = &track[pos..pos + mlen];
                    pos += mlen;
                    if meta == 0x51 {
                        assert_eq!(mlen, 3);
                        let us = (u32::from(payload[0]) << 16)
                            | (u32::from(payload[1]) << 8)
                            | u32::from(payload[2]);
                        assert_eq!(us, 500_000); // 120 BPM
                        seen_tempo = true;
                    } else if meta == 0x2F {
                        assert_eq!(mlen, 0);
                        saw_eot = true;
                    }
                } else if status & 0xF0 == 0xC0 {
                    pos += 1; // Program Change has 1 data byte
                } else if status & 0xF0 == 0x90 {
                    let note = track[pos] as usize;
                    let vel = track[pos + 1];
                    pos += 2;
                    assert!(vel > 0);
                    assert_eq!(
                        abs_tick % grid_step,
                        0,
                        "quantized tick {abs_tick} not on 1/16th grid"
                    );
                    active_notes[note] += 1;
                } else if status & 0xF0 == 0x80 {
                    let note = track[pos] as usize;
                    pos += 2;
                    assert_eq!(
                        abs_tick % grid_step,
                        0,
                        "quantized tick {abs_tick} not on 1/16th grid"
                    );
                    active_notes[note] -= 1;
                    assert!(
                        active_notes[note] >= 0,
                        "Note Off without matching Note On for MIDI {note}"
                    );
                } else {
                    panic!("unexpected MIDI status byte: {status:#x}");
                }
            }
            assert!(
                saw_eot,
                "track {track_count} missing End of Track meta event"
            );
            assert!(
                active_notes.iter().all(|&c| c == 0),
                "unbalanced Note On/Off counts in track {track_count}: {active_notes:?}"
            );
        }

        assert_eq!(cursor, bytes.len());
        assert_eq!(track_count, 3);
        assert!(seen_tempo);
    }

    /// A parsed MTrk chunk: name, program changes and note events (abs tick, on, ch, key).
    #[derive(Debug, Default)]
    struct ParsedTrack {
        name: String,
        programs: Vec<(u8, u8)>,
        notes: Vec<(u32, bool, u8, u8)>,
    }

    fn parse_smf(bytes: &[u8]) -> (u16, u16, Vec<ParsedTrack>) {
        assert_eq!(&bytes[0..4], b"MThd");
        assert_eq!(u16::from_be_bytes([bytes[8], bytes[9]]), 1, "SMF format 1");
        let ntracks = u16::from_be_bytes([bytes[10], bytes[11]]);
        let tpq = u16::from_be_bytes([bytes[12], bytes[13]]);
        let mut cursor = 14;
        let mut tracks = Vec::new();
        while cursor < bytes.len() {
            assert_eq!(&bytes[cursor..cursor + 4], b"MTrk");
            let len =
                u32::from_be_bytes(bytes[cursor + 4..cursor + 8].try_into().unwrap()) as usize;
            let track = &bytes[cursor + 8..cursor + 8 + len];
            cursor += 8 + len;
            let mut parsed = ParsedTrack::default();
            let (mut pos, mut tick, mut eot) = (0usize, 0u32, false);
            while pos < track.len() {
                assert!(!eot, "events after End of Track");
                tick += read_vlq(track, &mut pos);
                let status = track[pos];
                pos += 1;
                match status & 0xF0 {
                    0xF0 => {
                        assert_eq!(status, 0xFF);
                        let meta = track[pos];
                        pos += 1;
                        let mlen = read_vlq(track, &mut pos) as usize;
                        if meta == 0x03 {
                            parsed.name =
                                String::from_utf8(track[pos..pos + mlen].to_vec()).unwrap();
                        }
                        eot |= meta == 0x2F;
                        pos += mlen;
                    }
                    0xC0 => {
                        parsed.programs.push((status & 0x0F, track[pos]));
                        pos += 1;
                    }
                    0x90 | 0x80 => {
                        let on = status & 0xF0 == 0x90;
                        assert_eq!(on, track[pos + 1] > 0, "Note On must carry a velocity");
                        parsed.notes.push((tick, on, status & 0x0F, track[pos]));
                        pos += 2;
                    }
                    other => panic!("unexpected status {other:#x}"),
                }
            }
            assert!(eot, "track {:?} lacks End of Track", parsed.name);
            tracks.push(parsed);
        }
        assert_eq!(cursor, bytes.len());
        assert_eq!(usize::from(ntracks), tracks.len());
        (ntracks, tpq, tracks)
    }

    /// Every Note Off closes a sounding Note On, and nothing is left sounding.
    fn assert_balanced(track: &ParsedTrack) {
        let mut sounding = std::collections::HashMap::<(u8, u8), i32>::new();
        let mut last = 0;
        for &(tick, on, ch, key) in &track.notes {
            assert!(tick >= last, "ticks go backwards in {:?}", track.name);
            last = tick;
            let n = sounding.entry((ch, key)).or_default();
            *n += if on { 1 } else { -1 };
            assert!(
                (0..=1).contains(n),
                "{:?}: key {key} on ch {ch} count {n}",
                track.name
            );
        }
        assert!(
            sounding.values().all(|&n| n == 0),
            "{:?} leaves notes on",
            track.name
        );
    }

    fn note(midi: u8, start_s: f32, duration_s: f32) -> DetectedNote {
        DetectedNote {
            midi,
            start_s,
            duration_s,
            velocity: 100,
        }
    }

    fn multi_instrument_analysis() -> HarmonyAnalysis {
        let tracks = [
            (
                InstrumentClass::AcousticPiano,
                vec![note(60, 0.0, 1.0), note(64, 0.5, 1.0)],
            ),
            (
                InstrumentClass::ElectricPiano,
                vec![note(60, 0.0, 0.5), note(67, 1.0, 0.5)],
            ),
            (InstrumentClass::GuitarClean, vec![note(52, 0.25, 0.4)]),
            (InstrumentClass::GuitarDistortion, vec![note(40, 0.75, 0.6)]),
            (
                InstrumentClass::Drums,
                vec![note(36, 0.0, 0.01), note(38, 0.5, 0.01)],
            ),
            (InstrumentClass::Bass, vec![]),
        ];
        let instruments: Vec<DetectedInstrumentTrack> = tracks
            .into_iter()
            .map(|(class, notes)| DetectedInstrumentTrack::new(class, notes))
            .collect();
        let mut notes: Vec<DetectedNote> = instruments
            .iter()
            .filter(|t| !t.is_drum)
            .flat_map(|t| t.notes.iter().cloned())
            .collect();
        notes.sort_by(|a, b| a.start_s.total_cmp(&b.start_s).then(a.midi.cmp(&b.midi)));
        HarmonyAnalysis {
            duration_s: 2.0,
            bpm: 120.0,
            key: DetectedKey {
                root: 0,
                mode: KeyMode::Major,
                confidence: 0.8,
            },
            chords: vec![DetectedChord {
                root: 0,
                quality: ChordQuality::Major,
                start_s: 0.0,
                duration_s: 2.0,
                confidence: 0.9,
                midi_notes: chord_voicing(0, ChordQuality::Major),
            }],
            notes,
            instruments,
            engine: TranscriptionEngine::MultiInstrumentNeural,
        }
    }

    fn channels_of(track: &ParsedTrack) -> std::collections::BTreeSet<u8> {
        track.notes.iter().map(|n| n.2).collect()
    }

    #[test]
    fn every_instrument_class_owns_a_distinct_channel_and_drums_sit_on_channel_10() {
        let channels: std::collections::BTreeSet<u8> = InstrumentClass::ALL
            .iter()
            .map(|c| c.midi_channel())
            .collect();
        assert_eq!(channels.len(), InstrumentClass::ALL.len());
        assert!(channels.iter().all(|&c| c < 16));
        for (ix, class) in InstrumentClass::ALL.iter().enumerate() {
            assert_eq!(
                usize::from(class.midi_channel()),
                ix,
                "ALL is in channel order"
            );
            assert!(class.gm_program() < 128);
            assert!(!class.label().is_empty());
        }
        assert_eq!(InstrumentClass::Drums.midi_channel(), GM_DRUM_CHANNEL);
        assert!(InstrumentClass::Drums.is_drum());
        assert_eq!(
            InstrumentClass::ALL.iter().filter(|c| c.is_drum()).count(),
            1
        );
        let piano_and_guitars = [
            InstrumentClass::AcousticPiano,
            InstrumentClass::ElectricPiano,
            InstrumentClass::GuitarClean,
            InstrumentClass::GuitarDistortion,
        ];
        let chs: Vec<u8> = piano_and_guitars.iter().map(|c| c.midi_channel()).collect();
        assert_eq!(chs, [0, 1, 2, 3]);
        let track = DetectedInstrumentTrack::new(InstrumentClass::ElectricPiano, Vec::new());
        assert_eq!(
            (track.gm_program, track.midi_channel, track.is_drum),
            (4, 1, false)
        );
    }

    #[test]
    fn multi_instrument_export_writes_one_track_and_channel_per_instrument() {
        let analysis = multi_instrument_analysis();
        let bytes = encode_smf(&analysis, "Band", MidiExportOptions::default());
        let (ntracks, tpq, tracks) = parse_smf(&bytes);
        assert_eq!(tpq, DEFAULT_TPQ);
        // tempo + chords + piano, e.piano, clean, distortion, drums (empty Bass skipped)
        assert_eq!(ntracks, 7);
        let names: Vec<&str> = tracks.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Band",
                "Chords",
                "Acoustic Piano",
                "Electric Piano",
                "Guitar (Clean)",
                "Guitar (Distortion)",
                "Drums"
            ]
        );
        let expect = [
            ("Acoustic Piano", 0u8, Some(0u8), 2usize),
            ("Electric Piano", 1, Some(4), 2),
            ("Guitar (Clean)", 2, Some(24), 1),
            ("Guitar (Distortion)", 3, Some(30), 1),
            ("Drums", 9, None, 2),
        ];
        for (name, ch, program, count) in expect {
            let t = tracks.iter().find(|t| t.name == name).unwrap();
            assert_eq!(channels_of(t), [ch].into(), "{name} channel");
            match program {
                Some(p) => assert_eq!(t.programs, [(ch, p)], "{name} program"),
                None => assert!(t.programs.is_empty(), "drums take no Program Change"),
            }
            assert_eq!(
                t.notes.iter().filter(|n| n.1).count(),
                count,
                "{name} notes"
            );
            assert_balanced(t);
        }
        // The Chords track never shares a channel with an instrument.
        let chords = &tracks[1];
        assert_eq!(channels_of(chords), [15].into());
        assert_eq!(chords.programs, [(15, 0)]);
        assert_balanced(chords);
        let mut all_note_channels = std::collections::BTreeSet::new();
        for t in &tracks[1..] {
            let chs = channels_of(t);
            assert_eq!(chs.len(), 1);
            assert!(
                all_note_channels.insert(*chs.first().unwrap()),
                "{} collides",
                t.name
            );
        }
    }

    #[test]
    fn chords_move_off_channel_15_when_an_instrument_needs_it() {
        let mut analysis = multi_instrument_analysis();
        analysis.instruments.push(DetectedInstrumentTrack::new(
            InstrumentClass::Other,
            vec![note(70, 0.0, 0.5)],
        ));
        analysis.instruments.push(DetectedInstrumentTrack::new(
            InstrumentClass::Vocal,
            vec![note(72, 0.0, 0.5)],
        ));
        let (_, _, tracks) = parse_smf(&encode_smf(&analysis, "", MidiExportOptions::default()));
        let chords = tracks.iter().find(|t| t.name == "Chords").unwrap();
        // 15 = Other, 14 = Vocal, so the highest free channel is 13.
        assert_eq!(channels_of(chords), [13].into());
        assert_eq!(tracks[0].name, "Pawse Export");
    }

    #[test]
    fn instrument_selection_exports_only_the_chosen_classes() {
        let analysis = multi_instrument_analysis();
        let options = MidiExportOptions {
            include_chords: false,
            include_instruments: Some(vec![
                InstrumentClass::ElectricPiano,
                InstrumentClass::Drums,
                InstrumentClass::Strings,
            ]),
            ..Default::default()
        };
        let (ntracks, _, tracks) = parse_smf(&encode_smf(&analysis, "Sel", options));
        assert_eq!(ntracks, 3);
        let names: Vec<&str> = tracks.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["Sel", "Electric Piano", "Drums"]);

        let none = MidiExportOptions {
            include_chords: false,
            include_instruments: Some(Vec::new()),
            ..Default::default()
        };
        let (ntracks, _, _) = parse_smf(&encode_smf(&analysis, "None", none));
        assert_eq!(ntracks, 1, "an empty selection writes only the tempo track");
    }

    #[test]
    fn without_instruments_the_legacy_two_channel_layout_is_kept() {
        let mut analysis = multi_instrument_analysis();
        analysis.instruments.clear();
        analysis.engine = TranscriptionEngine::FastHarmonyOnly;
        let options = MidiExportOptions {
            include_instruments: Some(vec![InstrumentClass::Drums]),
            ..Default::default()
        };
        let (ntracks, _, tracks) = parse_smf(&encode_smf(&analysis, "Legacy", options));
        assert_eq!(ntracks, 3);
        assert_eq!(tracks[1].name, "Chords");
        assert_eq!(channels_of(&tracks[1]), [0].into());
        assert_eq!(tracks[2].name, "Notes");
        assert_eq!(channels_of(&tracks[2]), [1].into());
        assert_eq!(tracks[2].programs, [(1, 4)]);
        // Six flat notes; piano and e.piano both start C4 at 0 s, which merge into one.
        assert_eq!(analysis.notes.len(), 6);
        assert_eq!(tracks[2].notes.iter().filter(|n| n.1).count(), 5);
        assert_balanced(&tracks[2]);
    }

    #[test]
    fn quantized_instrument_tracks_stay_on_the_grid_and_balanced() {
        let mut analysis = multi_instrument_analysis();
        // Overlapping and near-duplicate notes of one key, which quantize onto each other.
        analysis.instruments[0].notes.extend([
            note(60, 0.02, 0.3),
            note(60, 0.4, 1.2),
            note(61, 0.51, 0.001),
            note(61, 0.52, 0.2),
        ]);
        let options = MidiExportOptions {
            quantize: true,
            ..Default::default()
        };
        let (_, tpq, tracks) = parse_smf(&encode_smf(&analysis, "Q", options));
        let step = u32::from(tpq) / 4;
        for t in &tracks[1..] {
            assert_balanced(t);
            for &(tick, _, _, _) in &t.notes {
                assert_eq!(tick % step, 0, "{}: tick {tick} off the 1/16 grid", t.name);
            }
        }
        let piano = tracks.iter().find(|t| t.name == "Acoustic Piano").unwrap();
        let ons_60 = piano.notes.iter().filter(|n| n.1 && n.3 == 60).count();
        assert_eq!(
            ons_60, 2,
            "0.0 and 0.02 merge onto one onset; 0.4 stays separate"
        );
        let ons_61 = piano.notes.iter().filter(|n| n.1 && n.3 == 61).count();
        assert_eq!(ons_61, 1);
    }

    #[test]
    fn unquantized_note_times_round_trip_through_ticks() {
        let analysis = multi_instrument_analysis();
        let (_, tpq, tracks) = parse_smf(&encode_smf(&analysis, "T", MidiExportOptions::default()));
        let ticks_per_sec = f64::from(tpq) * 2.0; // 120 BPM
        let piano = tracks.iter().find(|t| t.name == "Acoustic Piano").unwrap();
        let onsets: Vec<f64> = piano
            .notes
            .iter()
            .filter(|n| n.1)
            .map(|n| f64::from(n.0) / ticks_per_sec)
            .collect();
        assert_eq!(onsets, [0.0, 0.5]);
        let ep = tracks.iter().find(|t| t.name == "Electric Piano").unwrap();
        let ep_offs: Vec<f64> = ep
            .notes
            .iter()
            .filter(|n| !n.1)
            .map(|n| f64::from(n.0) / ticks_per_sec)
            .collect();
        assert_eq!(ep_offs, [0.5, 1.5]);
    }
}
