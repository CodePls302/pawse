//! Standard MIDI File (SMF Format 1) `.mid` encoder for [`HarmonyAnalysis`].
//!
//! Writes a compliant Format 1 multi-track `.mid` byte stream containing:
//! - Track 0: Track Name, Time Signature (4/4), Set Tempo (`FF 51 03`), Key
//!   Signature (`FF 59 02`), End of Track (`FF 2F 00`).
//! - Optional Track 1: Detected Chords (Channel 0, Acoustic Grand Piano).
//! - Optional Track 2: Detected Notes / Melody (Channel 1, Electric Piano).

use crate::harmony::{DetectedChord, DetectedKey, DetectedNote, HarmonyAnalysis, KeyMode};

/// Default MIDI resolution (ticks per quarter note).
pub const DEFAULT_TPQ: u16 = 480;

/// Options controlling what gets written into the exported `.mid` file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MidiExportOptions {
    pub include_chords: bool,
    pub include_notes: bool,
    /// Snap event start times and durations to the nearest 1/16th-note grid.
    pub quantize: bool,
    pub ticks_per_quarter: u16,
}

impl Default for MidiExportOptions {
    fn default() -> Self {
        Self {
            include_chords: true,
            include_notes: true,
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

    let mut tracks: Vec<Vec<u8>> = Vec::with_capacity(3);
    tracks.push(build_tempo_track(title, us_per_quarter, analysis.key));

    if options.include_chords {
        tracks.push(build_chords_track(
            &analysis.chords,
            ticks_per_sec,
            tpq,
            options.quantize,
        ));
    }
    if options.include_notes {
        tracks.push(build_notes_track(
            &analysis.notes,
            ticks_per_sec,
            tpq,
            options.quantize,
        ));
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
    tpq: u16,
    quantize: bool,
) -> Vec<u8> {
    let grid = quantize.then_some((u32::from(tpq) / 4).max(1));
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
                channel: 0,
                note: n,
                velocity: vel,
            });
            events.push(MidiNoteEvent {
                tick: end,
                is_on: false,
                channel: 0,
                note: n,
                velocity: 0,
            });
        }
    }
    encode_note_track("Chords", 0, 0, &mut events)
}

fn build_notes_track(
    notes: &[DetectedNote],
    ticks_per_sec: f64,
    tpq: u16,
    quantize: bool,
) -> Vec<u8> {
    let grid = quantize.then_some((u32::from(tpq) / 4).max(1));
    let min_ticks = grid.unwrap_or(10);
    let mut events = Vec::with_capacity(notes.len() * 2);
    for note in notes {
        let start = secs_to_tick(note.start_s, ticks_per_sec, grid);
        let end = secs_to_tick(note.start_s + note.duration_s, ticks_per_sec, grid)
            .max(start.saturating_add(min_ticks));
        let n = note.midi.min(127);
        let vel = note.velocity.clamp(1, 127);
        events.push(MidiNoteEvent {
            tick: start,
            is_on: true,
            channel: 1,
            note: n,
            velocity: vel,
        });
        events.push(MidiNoteEvent {
            tick: end,
            is_on: false,
            channel: 1,
            note: n,
            velocity: 0,
        });
    }
    encode_note_track("Notes", 1, 4, &mut events)
}

fn encode_note_track(
    track_name: &str,
    channel: u8,
    program: u8,
    events: &mut [MidiNoteEvent],
) -> Vec<u8> {
    // Sort strictly monotonically by tick, ordering Note Off before Note On on equal ticks.
    events.sort_by_key(|e| (e.tick, e.is_on, e.note));

    let mut data = Vec::with_capacity(events.len() * 5 + 32);
    push_meta(0, 0x03, track_name.as_bytes(), &mut data);
    // Program Change (0xCn <program>)
    push_vlq(0, &mut data);
    data.push(0xC0 | (channel & 0x0F));
    data.push(program & 0x7F);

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
    use crate::harmony::{ChordQuality, chord_voicing};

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
        };

        let bytes = encode_smf(
            &analysis,
            "Test Song",
            MidiExportOptions {
                include_chords: true,
                include_notes: true,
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
}
