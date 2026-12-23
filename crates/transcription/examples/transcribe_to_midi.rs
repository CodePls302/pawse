//! End-to-end: audio file → chords/key/BPM (HarmonyAnalyzer) + YourMT3+
//! multi-instrument transcription → multi-channel `.mid` via `spectrum::midi`.
//!
//! ```text
//! PAWSE_TRANSCRIPTION_MODEL_DIR=/path/to/yourmt3-plus \
//!   cargo run --release -p transcription --example transcribe_to_midi -- in.wav out.mid [tokens.json]
//! ```
//! Without `PAWSE_TRANSCRIPTION_MODEL_DIR` the graphs are downloaded (~190 MB) to
//! the platform data directory's `pawse/models/yourmt3-plus`.

#[path = "../tests/support/mod.rs"]
mod support;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32};
use std::time::Instant;

use spectrum::harmony::HarmonyAnalyzer;
use spectrum::midi::{MidiExportOptions, encode_smf};
use transcription::frontend::SAMPLE_RATE;
use transcription::{TranscribeOptions, model_file};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (Some(input), Some(output)) = (args.get(1), args.get(2)) else {
        eprintln!("usage: transcribe_to_midi <audio> <out.mid> [tokens.json]");
        std::process::exit(2);
    };
    let input = Path::new(input);
    let fallback_root = std::env::temp_dir().join("pawse-models");
    let dir = model_file::model_dir(&fallback_root);
    let paths = model_file::ensure(
        &dir,
        &|done, total| {
            if done < total {
                eprint!("\rdownloading model {} / {} MB", done >> 20, total >> 20);
            }
        },
        &|| false,
    )
    .expect("model files");

    let t0 = Instant::now();
    let (mono, rate) = support::decode_mono(input);
    let decode_s = t0.elapsed().as_secs_f64();

    let t1 = Instant::now();
    let mut analyzer = HarmonyAnalyzer::new(rate);
    analyzer.push_mono(&mono);
    let mut analysis = analyzer.finish();
    let harmony_s = t1.elapsed().as_secs_f64();

    let t2 = Instant::now();
    let models = transcription::load_models(&paths).expect("load models");
    let load_s = t2.elapsed().as_secs_f64();

    let t3 = Instant::now();
    let samples_16k = transcription::frontend::resample_to_16k(&mono, rate);
    let progress = AtomicU32::new(0);
    let cancel = AtomicBool::new(false);
    let options = TranscribeOptions::default();
    let rows = transcription::engine::transcribe_segments(
        &models,
        &samples_16k,
        options.workers,
        &progress,
        &cancel,
    )
    .expect("transcribe");
    let infer_s = t3.elapsed().as_secs_f64();
    if let Some(tokens_path) = args.get(3) {
        std::fs::write(tokens_path, serde_json::to_string(&rows).unwrap()).unwrap();
    }
    let duration_s = samples_16k.len() as f64 / f64::from(SAMPLE_RATE);
    transcription::transcription_from_tokens(&rows, samples_16k.len()).merge_into(&mut analysis);

    let title = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let bytes = encode_smf(&analysis, &title, MidiExportOptions::default());
    std::fs::write(PathBuf::from(output), &bytes).expect("write .mid");

    let per_track: Vec<String> = analysis
        .instruments
        .iter()
        .map(|t| {
            format!(
                "{{\"class\":\"{}\",\"channel\":{},\"program\":{},\"notes\":{}}}",
                t.class.label(),
                t.midi_channel,
                t.gm_program,
                t.notes.len()
            )
        })
        .collect();
    println!(
        "{{\"input\":\"{}\",\"rate\":{rate},\"audio_s\":{duration_s:.2},\"segments\":{},\"workers\":{},\
         \"decode_s\":{decode_s:.2},\"harmony_s\":{harmony_s:.2},\"load_s\":{load_s:.2},\"infer_s\":{infer_s:.2},\
         \"rtf\":{:.3},\"bpm\":{:.1},\"key\":\"{}\",\"chords\":{},\"pitched_notes\":{},\"tracks\":[{}],\"midi_bytes\":{}}}",
        input.display(),
        rows.len(),
        options.workers,
        infer_s / duration_s,
        analysis.bpm,
        analysis.key.label(),
        analysis.chords.len(),
        analysis.notes.len(),
        per_track.join(","),
        bytes.len()
    );
}
