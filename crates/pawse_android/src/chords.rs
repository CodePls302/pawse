//! Chords, notes, key and tempo of one track at a time, for its page and for a MIDI file.
//!
//! The analysis is the desktop's (`chord_notes`). What is a phone's own is its memory:
//! writing down every instrument takes a lot of it, and Android ends an app that takes too
//! much, so that is looked at before and while it runs.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use chord_notes::{
    AnalysisMode, AnalysisProgress, DecodeAnalyzeError, ExportChoice, Neural, Stage,
    format_timestamp, has_exportable_tracks, instrument_rgb, midi_file_name, roll_pitch_range,
};
use i18n::{phone_text, strings};
use serde_json::{Value, json};
use spectrum::harmony::{HarmonyAnalysis, InstrumentClass, KeyMode, midi_note_name};
use spectrum::midi::encode_smf;

use crate::app::lock;
use crate::commands::{Answer, Args, text_of};
use crate::jobs::{Jobs, Progress};

const JOB: &str = "chords";

/// What is on the page.
#[derive(Default)]
struct Sheet {
    /// Counts the analyses: one that was replaced has nothing to say any more.
    run: u64,
    /// To listen to it again, the other way.
    piece: Option<Piece>,
    title: String,
    detail: String,
    progress: Arc<AnalysisProgress>,
    running: bool,
    failure: Option<String>,
    found: Option<Arc<HarmonyAnalysis>>,
    choice: ExportChoice,
    /// Instruments that were tapped away in the piano roll.
    hidden: HashSet<InstrumentClass>,
}

pub struct Chords {
    jobs: Jobs,
    models: PathBuf,
    sheet: Arc<Mutex<Sheet>>,
}

/// What to listen to.
#[derive(Clone)]
pub struct Piece {
    pub title: String,
    pub detail: String,
    pub file: PathBuf,
    pub start_ms: i32,
    pub length_ms: Option<i64>,
}

fn name_of(class: InstrumentClass) -> &'static str {
    match class {
        InstrumentClass::AcousticPiano => "instrument_piano",
        InstrumentClass::ElectricPiano => "instrument_electric_piano",
        InstrumentClass::GuitarClean => "instrument_guitar",
        InstrumentClass::GuitarDistortion => "instrument_distorted_guitar",
        InstrumentClass::Bass => "instrument_bass",
        InstrumentClass::Organ => "instrument_organ",
        InstrumentClass::Strings => "instrument_strings",
        InstrumentClass::Brass => "instrument_brass",
        InstrumentClass::Reed => "instrument_reed",
        InstrumentClass::Drums => "instrument_drums",
        InstrumentClass::Pipe => "instrument_pipe",
        InstrumentClass::ChromaticPercussion => "instrument_percussion",
        InstrumentClass::SynthLead => "instrument_lead",
        InstrumentClass::SynthPad => "instrument_pad",
        InstrumentClass::Vocal => "instrument_voice",
        InstrumentClass::Other => "instrument_other",
    }
}

fn millis(seconds: f32) -> i64 {
    (f64::from(seconds) * 1000.).round() as i64
}

impl Chords {
    pub fn new(jobs: Jobs, private: &Path) -> Self {
        Self {
            jobs,
            models: private.join("models"),
            sheet: Arc::default(),
        }
    }

    fn sheet(&self) -> MutexGuard<'_, Sheet> {
        lock(&self.sheet)
    }

    pub fn run(&self, action: &str, args: &Args) -> Answer {
        match action {
            "state" => return Ok(self.state()),
            "result" => return Ok(self.result()),
            "roll" => return Ok(self.roll()),
            "stop" => self.stop(),
            "choose" => self.choose(args)?,
            "save" => return self.save(Path::new(args.text("file")?)),
            "forget" => {
                self.stop();
                neural::forget(&self.models).map_err(text_of)?;
            }
            _ => return Err(format!("no such command: chords.{action}")),
        }
        Ok(Value::Null)
    }

    /// End what is running. What it found so far is of no use to anybody.
    fn stop(&self) {
        let mut sheet = self.sheet();
        self.jobs.stop(&job(sheet.run));
        sheet.run += 1;
        sheet.running = false;
    }

    /// Listen to `piece` in place of what was there before. With `every_instrument` the model
    /// is fetched if it is not there: the listener has agreed to that by now.
    pub fn analyse(&self, piece: Piece, every_instrument: bool) -> Result<(), String> {
        self.stop();
        let workers = if every_instrument {
            Some(neural::workers()?)
        } else {
            None
        };
        let progress = Arc::new(AnalysisProgress::default());
        let run = {
            let mut sheet = self.sheet();
            *sheet = Sheet {
                run: sheet.run,
                title: piece.title.clone(),
                detail: piece.detail.clone(),
                piece: Some(piece.clone()),
                progress: Arc::clone(&progress),
                running: true,
                ..Sheet::default()
            };
            sheet.run
        };
        let sheet = Arc::clone(&self.sheet);
        let neural = Neural {
            model_dir: Some(neural::directory(&self.models)),
            workers,
        };
        let mode = if every_instrument {
            AnalysisMode::MultiInstrumentAi
        } else {
            AnalysisMode::FastChordsAndNotes
        };
        let (file, start, length) = (piece.file, piece.start_ms, piece.length_ms);
        self.jobs.run(&job(run), move |job: &Progress| {
            let short = AtomicBool::new(false);
            let found = neural::watching(every_instrument, job, &short, || {
                chord_notes::analyze_local_file_with_mode(
                    &file,
                    start,
                    length,
                    mode,
                    &neural,
                    &progress,
                    job.stop_flag(),
                )
            });
            let mut sheet = lock(&sheet);
            if sheet.run != run {
                return Ok(());
            }
            sheet.running = false;
            match found {
                Ok(found) => sheet.found = Some(Arc::new(found)),
                Err(_) if short.load(Ordering::Relaxed) => {
                    sheet.failure = Some(phone_text("chords_memory_lost", &[]));
                }
                Err(DecodeAnalyzeError::Cancelled) => {}
                Err(error) => {
                    log::warn!("chords: {error}");
                    sheet.failure = Some(match error {
                        DecodeAnalyzeError::Transcription(why) => {
                            phone_text("chords_failed_t", &[&why])
                        }
                        _ => phone_text("chords_unreadable", &[]),
                    });
                }
            }
            Ok(())
        });
        Ok(())
    }

    /// What was listened to last.
    pub fn piece(&self) -> Option<Piece> {
        self.sheet().piece.clone()
    }

    pub fn fail(&self, why: String) {
        self.stop();
        let mut sheet = self.sheet();
        *sheet = Sheet {
            run: sheet.run,
            failure: Some(why),
            ..Sheet::default()
        };
    }

    fn state(&self) -> Value {
        let sheet = self.sheet();
        let progress = &sheet.progress;
        let doing = match progress.stage() {
            Stage::Decoding => phone_text("chords_decoding", &[]),
            Stage::DownloadingModel => {
                let size = |bytes: &std::sync::atomic::AtomicU64| {
                    strings().size(bytes.load(Ordering::Relaxed))
                };
                let (done, all) = (
                    size(&progress.downloaded_bytes),
                    size(&progress.download_total_bytes),
                );
                phone_text("model_fetching_t", &[&done, &all])
            }
            Stage::LoadingModel => phone_text("chords_loading", &[]),
            Stage::Transcribing => {
                let percent = progress.stage_permille.load(Ordering::Relaxed) / 10;
                phone_text("chords_transcribing_t", &[&percent.to_string()])
            }
        };
        json!({
            "run": sheet.run,
            "title": sheet.title,
            "detail": sheet.detail,
            "running": sheet.running,
            "permille": progress.permille.load(Ordering::Relaxed),
            "doing": doing,
            "failure": sheet.failure,
            "found": sheet.found.is_some(),
            "every_instrument": neural::EXISTS,
            "model": neural::is_there(&self.models),
            "size": strings().size(neural::SIZE),
            "short_of_memory": neural::workers().is_err(),
        })
    }

    fn result(&self) -> Value {
        let sheet = self.sheet();
        let Some(found) = &sheet.found else {
            return Value::Null;
        };
        let label = found.key.label();
        let root = label.split(' ').next().unwrap_or_default();
        let key = match found.key.mode {
            KeyMode::Major => "chords_key_major_t",
            KeyMode::Minor => "chords_key_minor_t",
        };
        let chords = found.chords.iter().map(|chord| {
            let notes = chord.midi_notes.iter().map(|&note| midi_note_name(note));
            json!([
                format_timestamp(chord.start_s),
                chord.symbol(),
                notes.collect::<Vec<_>>().join(" "),
                format!("{:.1} s", chord.duration_s),
            ])
        });
        let instruments = found.instruments.iter().map(|track| {
            json!({
                "name": phone_text(name_of(track.class), &[]),
                "color": instrument_rgb(track.class) | 0xff00_0000,
                "count": track.notes.len(),
                "hidden": sheet.hidden.contains(&track.class),
                "saved": !sheet.choice.excluded.contains(&track.class),
            })
        });
        json!({
            "key": phone_text(key, &[root]),
            "tempo": format!("{:.0} BPM", found.bpm),
            "notes": found.notes.len(),
            "chords": chords.collect::<Vec<_>>(),
            "instruments": instruments.collect::<Vec<_>>(),
            "with_chords": sheet.choice.chords,
            "with_notes": sheet.choice.notes,
            "quantize": sheet.choice.quantize,
        })
    }

    /// What the piano roll draws, in milliseconds and MIDI notes, one flat list per kind.
    fn roll(&self) -> Value {
        let sheet = self.sheet();
        let Some(found) = &sheet.found else {
            return Value::Null;
        };
        let (low, high) = roll_pitch_range(found, &sheet.hidden);
        let flat = |notes: &[spectrum::harmony::DetectedNote]| -> Vec<i64> {
            let notes = notes.iter();
            notes
                .flat_map(|note| {
                    [
                        i64::from(note.midi),
                        millis(note.start_s),
                        millis(note.duration_s),
                        i64::from(note.velocity),
                    ]
                })
                .collect()
        };
        let mut tracks = Vec::new();
        if found.instruments.is_empty() {
            tracks.push(json!({ "notes": flat(&found.notes) }));
        }
        for track in &found.instruments {
            if !sheet.hidden.contains(&track.class) {
                tracks.push(json!({
                    "color": instrument_rgb(track.class) | 0xff00_0000,
                    "drums": track.is_drum,
                    "notes": flat(&track.notes),
                }));
            }
        }
        let chords = found.chords.iter().map(|chord| {
            json!([
                chord.symbol(),
                millis(chord.start_s),
                millis(chord.duration_s)
            ])
        });
        json!({
            "length": millis(found.duration_s),
            "low": low,
            "high": high,
            "chords": chords.collect::<Vec<_>>(),
            "tracks": tracks,
        })
    }

    fn choose(&self, args: &Args) -> Result<(), String> {
        let mut sheet = self.sheet();
        let on = args.on("on");
        match args.text("what")? {
            "chords" => sheet.choice.chords = on,
            "notes" => sheet.choice.notes = on,
            "quantize" => sheet.choice.quantize = on,
            what @ ("saved" | "shown") => {
                let index = args.index("instrument")?;
                let track = sheet.found.as_ref().and_then(|f| f.instruments.get(index));
                let class = track.ok_or("no such instrument")?.class;
                let without = if what == "saved" {
                    &mut sheet.choice.excluded
                } else {
                    &mut sheet.hidden
                };
                if on {
                    without.remove(&class);
                } else {
                    without.insert(class);
                }
            }
            what => return Err(format!("no such choice: {what}")),
        }
        Ok(())
    }

    /// Write the MIDI file to `to`. Answers with the name proposed for it, or with nothing if
    /// everything is switched off.
    fn save(&self, to: &Path) -> Answer {
        let sheet = self.sheet();
        let Some(found) = &sheet.found else {
            return Ok(Value::Null);
        };
        let options = sheet.choice.options(found);
        if !has_exportable_tracks(found, &options) {
            return Ok(Value::Null);
        }
        std::fs::write(to, encode_smf(found, &sheet.title, options)).map_err(text_of)?;
        Ok(json!(midi_file_name(&sheet.title)))
    }
}

fn job(run: u64) -> String {
    format!("{JOB}{run}")
}

/// YourMT3+, which 32-bit phones go without: its graphs and what it computes with them don't
/// fit next to everything else in their address space.
#[cfg(target_pointer_width = "64")]
mod neural {
    use std::io;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use chord_notes::transcription;
    use i18n::{phone_text, strings};
    use transcription::model_file;

    use crate::jobs::Progress;

    pub const EXISTS: bool = true;
    pub const SIZE: u64 = transcription::TOTAL_DOWNLOAD_BYTES;

    /// What the graphs take, and each segment that is worked on, a little more than measured:
    /// 400 MB with one and 560 MB with two on arm64.
    const GRAPHS: u64 = 300 << 20;
    const WORKER: u64 = 200 << 20;
    /// Android starts to end apps around here.
    const RESERVE: u64 = 300 << 20;
    /// More would only make the phone hot.
    const MAX_WORKERS: u64 = 3;
    const LOOK_EVERY: Duration = Duration::from_millis(500);

    pub fn directory(models: &Path) -> PathBuf {
        models.join(model_file::MODEL_SUBDIR)
    }

    pub fn is_there(models: &Path) -> bool {
        model_file::models_cached(&directory(models))
    }

    pub fn forget(models: &Path) -> io::Result<()> {
        match std::fs::remove_dir_all(directory(models)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    /// Bytes of memory: all there is, and what is free or can be freed at once.
    fn memory() -> Option<(u64, u64)> {
        let text = std::fs::read_to_string("/proc/meminfo").ok()?;
        let of = |name: &str| {
            let line = text.lines().find_map(|line| line.strip_prefix(name))?;
            let kilobytes: u64 = line.split_whitespace().next()?.parse().ok()?;
            Some(kilobytes << 10)
        };
        Some((of("MemTotal:")?, of("MemAvailable:")?))
    }

    /// How many segments fit into `available` bytes at a time, or why not even one does.
    pub(super) fn fitting(total: u64, available: u64) -> Result<usize, String> {
        let least = GRAPHS + WORKER + RESERVE;
        let size = |bytes: u64| strings().size(bytes);
        if available < least {
            // Half of the memory is Android's own on a phone with little of it.
            return Err(if total / 2 < least {
                phone_text("chords_too_small_t", &[&size(least)])
            } else {
                phone_text("chords_memory_t", &[&size(least), &size(available)])
            });
        }
        let more = (available - least) / WORKER;
        Ok((1 + more).min(MAX_WORKERS) as usize)
    }

    pub fn workers() -> Result<usize, String> {
        match memory() {
            Some((total, available)) => {
                let fitting = fitting(total, available)?;
                Ok(fitting.min(transcription::default_workers()))
            }
            // Not on a phone.
            None => Ok(1),
        }
    }

    /// Do `work`, and give up when the phone gets short of memory, which `short` then says.
    pub fn watching<T>(
        on: bool,
        job: &Progress,
        short: &AtomicBool,
        work: impl FnOnce() -> T,
    ) -> T {
        if !on {
            return work();
        }
        std::thread::scope(|scope| {
            let (over, wait) = std::sync::mpsc::channel::<()>();
            scope.spawn(move || {
                while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
                    wait.recv_timeout(LOOK_EVERY)
                {
                    if memory().is_some_and(|(_, available)| available < RESERVE / 2) {
                        short.store(true, Ordering::Relaxed);
                        job.stop_flag().store(true, Ordering::Relaxed);
                    }
                }
            });
            let done = work();
            drop(over);
            // That is too much to keep for the next time.
            transcription::unload_models();
            done
        })
    }
}

#[cfg(not(target_pointer_width = "64"))]
mod neural {
    use std::io;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::AtomicBool;

    use crate::jobs::Progress;

    pub const EXISTS: bool = false;
    pub const SIZE: u64 = 0;

    pub fn directory(models: &Path) -> PathBuf {
        models.to_path_buf()
    }

    pub fn is_there(_: &Path) -> bool {
        false
    }

    pub fn forget(_: &Path) -> io::Result<()> {
        Ok(())
    }

    pub fn workers() -> Result<usize, String> {
        Err("not on this phone".to_string())
    }

    pub fn watching<T>(_: bool, _: &Progress, _: &AtomicBool, work: impl FnOnce() -> T) -> T {
        work()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_many_segments_at_a_time_as_there_is_memory_for() {
        let mb = |mb: u64| mb << 20;
        assert_eq!(neural::fitting(mb(4000), mb(850)), Ok(1));
        assert_eq!(neural::fitting(mb(4000), mb(1050)), Ok(2));
        assert_eq!(neural::fitting(mb(16000), mb(9000)), Ok(3));
        let busy = neural::fitting(mb(4000), mb(700)).unwrap_err();
        let small = neural::fitting(mb(1500), mb(700)).unwrap_err();
        assert_ne!(busy, small);
        assert!(busy.contains("800") && busy.contains("700"), "{busy}");
    }
}
