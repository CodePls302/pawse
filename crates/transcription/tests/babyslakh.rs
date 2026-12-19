//! End-to-end check on BabySlakh (CC-BY-4.0) against its official per-stem MIDI:
//! audio → transcription → `spectrum::midi::encode_smf` → parse the exported
//! `.mid` back → onset F1 per instrument channel.
//!
//! Needs the dataset and the model graphs, so it is ignored by default:
//!
//! ```text
//! PAWSE_BABYSLAKH_DIR=/path/to/babyslakh_16k \
//! PAWSE_TRANSCRIPTION_MODEL_DIR=/path/to/yourmt3-plus \
//!   cargo test --release -p transcription --test babyslakh -- --ignored --nocapture
//! ```

mod support;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32};
use std::time::Instant;

use spectrum::harmony::{HarmonyAnalyzer, InstrumentClass};
use spectrum::midi::{MidiExportOptions, encode_smf};
use support::{MidiNote, onset_f1, read_midi_notes};
use transcription::{ModelPaths, TranscribeOptions, models_cached};

const ONSET_TOLERANCE_S: f64 = 0.05;

/// Exported `.mid` for `wav`, parsed back, plus the export's chords channel.
fn transcribe_and_export(models: &transcription::Models, wav: &Path) -> Vec<MidiNote> {
    let (mono, rate) = support::decode_mono(wav);
    let mut analyzer = HarmonyAnalyzer::new(rate);
    analyzer.push_mono(&mono);
    let mut analysis = analyzer.finish();
    let started = Instant::now();
    let progress = AtomicU32::new(0);
    let transcription = transcription::transcribe_mono(
        models,
        &mono,
        rate,
        &TranscribeOptions::default(),
        &progress,
        &AtomicBool::new(false),
    )
    .expect("transcription");
    assert_eq!(progress.into_inner(), 1000);
    eprintln!(
        "{}: {} segments in {:.1}s, tracks {:?}",
        wav.display(),
        transcription.segments,
        started.elapsed().as_secs_f64(),
        transcription
            .instruments
            .iter()
            .map(|t| (t.class.label(), t.midi_channel, t.notes.len()))
            .collect::<Vec<_>>()
    );
    transcription.merge_into(&mut analysis);
    let bytes = encode_smf(&analysis, "BabySlakh", MidiExportOptions::default());
    let notes = read_midi_notes(&bytes);

    // Chords on a channel of their own; every instrument on its canonical channel.
    let chord_channels: std::collections::BTreeSet<u8> = notes
        .iter()
        .filter(|n| n.track == "Chords")
        .map(|n| n.channel)
        .collect();
    let instrument_channels: std::collections::BTreeSet<u8> = notes
        .iter()
        .filter(|n| n.track != "Chords")
        .map(|n| n.channel)
        .collect();
    assert!(chord_channels.is_disjoint(&instrument_channels));
    for class in InstrumentClass::ALL {
        for n in notes.iter().filter(|n| n.track == class.label()) {
            assert_eq!(n.channel, class.midi_channel(), "{}", class.label());
            if !class.is_drum() {
                assert_eq!(n.program, class.gm_program(), "{}", class.label());
            }
        }
    }
    notes.into_iter().filter(|n| n.track != "Chords").collect()
}

fn reference(track_dir: &Path, stems: &[&str]) -> Vec<(f64, u8)> {
    stems
        .iter()
        .flat_map(|stem| {
            let bytes = std::fs::read(track_dir.join("MIDI").join(format!("{stem}.mid")))
                .expect("official MIDI");
            read_midi_notes(&bytes)
                .into_iter()
                .map(|n| (n.onset_s, n.key))
        })
        .collect()
}

fn on_channels(notes: &[MidiNote], channels: &[u8]) -> Vec<(f64, u8)> {
    notes
        .iter()
        .filter(|n| channels.contains(&n.channel))
        .map(|n| (n.onset_s, n.key))
        .collect()
}

struct Family {
    name: &'static str,
    stems: &'static [&'static str],
    channels: &'static [u8],
    min_f1: f64,
}

const PIANO: &[u8] = &[0];
const E_PIANO: &[u8] = &[1];
const GUITAR: &[u8] = &[2, 3];

/// Scores each family on its channels and the channel accuracy: of the notes that
/// match the union of the families' references by pitch and onset alone, the share
/// that sits on the right family's channel.
fn score(notes: &[MidiNote], track_dir: &Path, families: &[Family], min_channel_accuracy: f64) {
    let mut agnostic_ref = Vec::new();
    let mut class_matches = 0;
    for family in families {
        let ref_notes = reference(track_dir, family.stems);
        let est = on_channels(notes, family.channels);
        let (f1, matched) = onset_f1(&ref_notes, &est, ONSET_TOLERANCE_S);
        class_matches += matched;
        eprintln!(
            "  {:<15} ch {:?}: F1 {f1:.3} ({matched} matched, ref {}, est {})",
            family.name,
            family.channels.iter().map(|c| c + 1).collect::<Vec<_>>(),
            ref_notes.len(),
            est.len()
        );
        assert!(
            f1 >= family.min_f1,
            "{} F1 {f1:.3} < {}",
            family.name,
            family.min_f1
        );
        agnostic_ref.extend(ref_notes);
    }
    let all_channels: Vec<u8> = families
        .iter()
        .flat_map(|f| f.channels.iter().copied())
        .collect();
    let pitched: Vec<(f64, u8)> = notes
        .iter()
        .filter(|n| n.channel != 9)
        .map(|n| (n.onset_s, n.key))
        .collect();
    let (_, agnostic) = onset_f1(&agnostic_ref, &pitched, ONSET_TOLERANCE_S);
    let accuracy = class_matches as f64 / agnostic.max(1) as f64;
    eprintln!(
        "  channel accuracy {:.1}% ({class_matches} / {agnostic}); channels used {:?}",
        accuracy * 100.0,
        all_channels
    );
    assert!(
        accuracy >= min_channel_accuracy,
        "channel accuracy {accuracy:.3}"
    );
}

fn setup() -> Option<(PathBuf, std::sync::Arc<transcription::Models>)> {
    let (Some(data), Some(models)) = (
        std::env::var_os("PAWSE_BABYSLAKH_DIR"),
        std::env::var_os(transcription::model_file::MODEL_DIR_ENV),
    ) else {
        eprintln!("skipping: set PAWSE_BABYSLAKH_DIR and PAWSE_TRANSCRIPTION_MODEL_DIR");
        return None;
    };
    let model_dir = PathBuf::from(models);
    assert!(
        models_cached(&model_dir),
        "{} lacks the graphs",
        model_dir.display()
    );
    let models = transcription::load_models(&ModelPaths::in_dir(&model_dir)).expect("load");
    Some((PathBuf::from(data), models))
}

#[test]
#[ignore = "needs BabySlakh and the YourMT3+ graphs (~190 MB)"]
fn babyslakh_track00008_piano_solo_and_piano_ep_guitar_submix() {
    let Some((data, models)) = setup() else {
        return;
    };
    let track = data.join("Track00008");

    eprintln!("Track00008 S05 (Acoustic Grand Piano solo):");
    let solo = transcribe_and_export(&models, &track.join("stems").join("S05.wav"));
    score(
        &solo,
        &track,
        &[Family {
            name: "Acoustic Piano",
            stems: &["S05"],
            channels: PIANO,
            min_f1: 0.97,
        }],
        0.99,
    );

    eprintln!("Track00008 piano + electric piano + clean guitar submix:");
    let submix = transcribe_and_export(&models, &track.join("piano_ep_guitar_mix.wav"));
    score(
        &submix,
        &track,
        &[
            Family {
                name: "Acoustic Piano",
                stems: &["S05"],
                channels: PIANO,
                min_f1: 0.95,
            },
            Family {
                name: "Electric Piano",
                stems: &["S02"],
                channels: E_PIANO,
                min_f1: 0.70,
            },
            Family {
                name: "Guitar",
                stems: &["S03"],
                channels: GUITAR,
                min_f1: 0.75,
            },
        ],
        0.95,
    );
}
