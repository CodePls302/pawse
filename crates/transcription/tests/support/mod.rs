//! Shared helpers for the BabySlakh test and the `transcribe_to_midi` example:
//! decoding audio to mono, a small SMF reader with a tempo map, and onset F1.
#![allow(dead_code)]

use std::path::Path;

use audio_common::AudioSource;
use audio_decoder::Decoder;

/// Decode any supported file to mono f32 at its own sample rate.
pub fn decode_mono(path: &Path) -> (Vec<f32>, u32) {
    let mut decoder = Decoder::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let rate = decoder.params().sample_rate;
    let mut scratch = Vec::new();
    let mut mono = Vec::new();
    while let Some(batch) = decoder.next_buffer().expect("decode") {
        let ch = batch.metadata.channels.to_u8() as usize;
        if ch == 0 {
            continue;
        }
        batch.data.to_f32_into(&mut scratch);
        let frames = scratch.len() / ch;
        let cap = mono.len() + frames;
        spectrum::push_mono_frames(&scratch, ch, &mut mono, cap);
    }
    (mono, rate)
}

/// One note read back from a `.mid` file.
#[derive(Debug, Clone, PartialEq)]
pub struct MidiNote {
    pub onset_s: f64,
    pub offset_s: f64,
    pub key: u8,
    pub channel: u8,
    pub track: String,
    /// Last Program Change on the channel before the note (0 if none).
    pub program: u8,
}

fn read_vlq(b: &[u8], pos: &mut usize) -> u32 {
    let mut v = 0u32;
    loop {
        let byte = b[*pos];
        *pos += 1;
        v = (v << 7) | u32::from(byte & 0x7F);
        if byte & 0x80 == 0 {
            return v;
        }
    }
}

/// Every note of an SMF (format 0 or 1), timed with the file's tempo map.
pub fn read_midi_notes(bytes: &[u8]) -> Vec<MidiNote> {
    assert_eq!(&bytes[0..4], b"MThd");
    let division = u16::from_be_bytes([bytes[12], bytes[13]]);
    assert!(division & 0x8000 == 0, "SMPTE timing unsupported");
    let tpq = f64::from(division);

    // (abs tick, event) per track, then merged.
    enum Ev {
        Tempo(u32),
        On(u8, u8, u8),
        Off(u8, u8),
        Program(u8, u8),
    }
    let mut events: Vec<(u64, usize, usize, Ev)> = Vec::new();
    let mut names = Vec::new();
    let mut pos = 14;
    let mut track_ix = 0;
    while pos + 8 <= bytes.len() {
        let len = u32::from_be_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let is_track = &bytes[pos..pos + 4] == b"MTrk";
        let data = &bytes[pos + 8..pos + 8 + len];
        pos += 8 + len;
        if !is_track {
            continue;
        }
        let mut name = String::new();
        let (mut p, mut tick, mut running, mut seq) = (0usize, 0u64, 0u8, 0usize);
        while p < data.len() {
            tick += u64::from(read_vlq(data, &mut p));
            let mut status = data[p];
            if status & 0x80 != 0 {
                p += 1;
                if status < 0xF0 {
                    running = status;
                }
            } else {
                status = running;
            }
            seq += 1;
            match status {
                0xFF => {
                    let meta = data[p];
                    p += 1;
                    let l = read_vlq(data, &mut p) as usize;
                    let payload = &data[p..p + l];
                    p += l;
                    match meta {
                        0x03 => name = String::from_utf8_lossy(payload).into_owned(),
                        0x51 => events.push((
                            tick,
                            track_ix,
                            seq,
                            Ev::Tempo(
                                (u32::from(payload[0]) << 16)
                                    | (u32::from(payload[1]) << 8)
                                    | u32::from(payload[2]),
                            ),
                        )),
                        0x2F => break,
                        _ => {}
                    }
                }
                0xF0 | 0xF7 => {
                    let l = read_vlq(data, &mut p) as usize;
                    p += l;
                }
                s => {
                    let ch = s & 0x0F;
                    match s & 0xF0 {
                        0x90 => {
                            let (k, v) = (data[p], data[p + 1]);
                            p += 2;
                            let ev = if v > 0 {
                                Ev::On(ch, k, v)
                            } else {
                                Ev::Off(ch, k)
                            };
                            events.push((tick, track_ix, seq, ev));
                        }
                        0x80 => {
                            events.push((tick, track_ix, seq, Ev::Off(ch, data[p])));
                            p += 2;
                        }
                        0xC0 => {
                            events.push((tick, track_ix, seq, Ev::Program(ch, data[p])));
                            p += 1;
                        }
                        0xD0 => p += 1,
                        _ => p += 2,
                    }
                }
            }
        }
        names.push(name);
        track_ix += 1;
    }
    events.sort_by_key(|e| (e.0, e.1, e.2));

    let mut notes = Vec::new();
    let mut sounding: std::collections::HashMap<(usize, u8, u8), Vec<f64>> = Default::default();
    let mut programs = [0u8; 16];
    let (mut last_tick, mut seconds, mut us_per_q) = (0u64, 0.0f64, 500_000.0f64);
    for (tick, track, _, ev) in events {
        seconds += (tick - last_tick) as f64 / tpq * us_per_q / 1e6;
        last_tick = tick;
        match ev {
            Ev::Tempo(us) => us_per_q = f64::from(us),
            Ev::Program(ch, p) => programs[usize::from(ch)] = p,
            Ev::On(ch, k, _) => sounding.entry((track, ch, k)).or_default().push(seconds),
            Ev::Off(ch, k) => {
                if let Some(list) = sounding.get_mut(&(track, ch, k))
                    && !list.is_empty()
                {
                    let onset_s = list.remove(0);
                    notes.push(MidiNote {
                        onset_s,
                        offset_s: seconds,
                        key: k,
                        channel: ch,
                        track: names.get(track).cloned().unwrap_or_default(),
                        program: programs[usize::from(ch)],
                    });
                }
            }
        }
    }
    notes.sort_by(|a, b| a.onset_s.total_cmp(&b.onset_s).then(a.key.cmp(&b.key)));
    notes
}

/// Onset-only note F1 (same key, onsets within `tol_s`), maximum bipartite matching.
pub fn onset_f1(reference: &[(f64, u8)], estimate: &[(f64, u8)], tol_s: f64) -> (f64, usize) {
    // Candidate edges: per reference note, estimates of the same key in range.
    let mut by_key: std::collections::HashMap<u8, Vec<(f64, usize)>> = Default::default();
    for (j, &(t, k)) in estimate.iter().enumerate() {
        by_key.entry(k).or_default().push((t, j));
    }
    for list in by_key.values_mut() {
        list.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    let adj: Vec<Vec<usize>> = reference
        .iter()
        .map(|&(t, k)| {
            by_key.get(&k).map_or_else(Vec::new, |list| {
                let lo = list.partition_point(|e| e.0 < t - tol_s - 1e-9);
                list[lo..]
                    .iter()
                    .take_while(|e| e.0 <= t + tol_s + 1e-9)
                    .map(|e| e.1)
                    .collect()
            })
        })
        .collect();
    // Hopcroft–Karp would be faster; augmenting paths are plenty for a few thousand notes.
    let mut match_est: Vec<Option<usize>> = vec![None; estimate.len()];
    fn augment(
        r: usize,
        adj: &[Vec<usize>],
        seen: &mut [bool],
        match_est: &mut [Option<usize>],
    ) -> bool {
        for &e in &adj[r] {
            if seen[e] {
                continue;
            }
            seen[e] = true;
            if match_est[e].is_none_or(|other| augment(other, adj, seen, match_est)) {
                match_est[e] = Some(r);
                return true;
            }
        }
        false
    }
    let mut matched = 0;
    for r in 0..reference.len() {
        let mut seen = vec![false; estimate.len()];
        if augment(r, &adj, &mut seen, &mut match_est) {
            matched += 1;
        }
    }
    let p = if estimate.is_empty() {
        0.0
    } else {
        matched as f64 / estimate.len() as f64
    };
    let r = if reference.is_empty() {
        0.0
    } else {
        matched as f64 / reference.len() as f64
    };
    let f = if p + r > 0.0 {
        2.0 * p * r / (p + r)
    } else {
        0.0
    };
    (f, matched)
}
