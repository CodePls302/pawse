//! Tracks that sound alike: when the library is analysed, and what the queue does with it.
//! Only for 64-bit phones, see `similar_none.rs`.
//!
//! The analysis runs in the jobs of `AnalysisJob.java`, one pass each, and nowhere else.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use audio_embedding::EmbedError;
use audio_embedding::model_file::{self, MODEL};
use i18n::{phone_text, similar_strings, strings};
use music_library::{SoundGenres, Track};
use serde_json::{Value, json};
use similar_tracks::{Analysis, Familiarity, GAP, Options, Phase, SEEDS, SimilarTracks};

use crate::app::lock;
use crate::commands::{Answer, Args, text_of};
use crate::events;
use crate::jobs::{Jobs, Progress};
use crate::library::Library;
use crate::network::{Link, Network};
use crate::player::Player;
use crate::prefs::{Preferences, Store};
use crate::queue::random_seed;

/// The job that fetches the model.
const FETCHING: &str = "similar";
/// How many tracks are decoded at once. A phone does this next to other things, on its small
/// cores, and decoding is faster than the analysis of what was decoded.
const PREPARE_THREADS: usize = 2;

pub struct Similar {
    library: Arc<Library>,
    player: Arc<Player>,
    network: Arc<Network>,
    settings: Arc<Store>,
    jobs: Jobs,
    models: PathBuf,
    scratch: PathBuf,
    /// Finds in what is analysed so far. That of the last analysis, which knows what is new.
    search: Mutex<SimilarTracks>,
    running: Mutex<Option<Analysis>>,
    /// The name of the graphics processor. Asked for only when somebody wants the feature:
    /// it loads the driver.
    gpu: OnceLock<Option<String>>,
    /// The graphics processor computed something else than it should.
    unfit: AtomicBool,
}

/// The genres that were heard, when they are to be shown.
pub fn heard_genres(settings: &Preferences) -> Option<SoundGenres<'static>> {
    (settings.similar_tracks_enabled && settings.sound_genres_shown)
        .then(similar_tracks::genres::filter)
}

pub use similar_tracks::genres::albums as heard_in_albums;

impl Similar {
    pub fn new(
        library: Arc<Library>,
        player: Arc<Player>,
        network: Arc<Network>,
        settings: Arc<Store>,
        jobs: Jobs,
        private: &Path,
        cache: &Path,
    ) -> Self {
        let search = Mutex::new(SimilarTracks::new(library.shared_repo()));
        Self {
            library,
            player,
            network,
            settings,
            jobs,
            models: private.join("models"),
            scratch: cache.join("analysis"),
            search,
            running: Mutex::default(),
            gpu: OnceLock::new(),
            unfit: AtomicBool::new(false),
        }
    }

    pub fn run(&self, action: &str, _: &Args) -> Answer {
        match action {
            "state" => return self.state(),
            // Ends when the pass does. Whether there is a reason to come back soon.
            "analyse" => return self.analyse().map(Value::from),
            "stop" => self.stop(),
            "fetch" => self.fetch(),
            "forget" => {
                self.stop();
                self.jobs.stop(FETCHING);
                MODEL.remove_from(&self.models).map_err(text_of)?;
                events::changed("similar");
            }
            "radio" => self.radio()?,
            "mix" => self.mix()?,
            "go_on" => return Ok(json!(self.go_on())),
            _ => return Err(format!("no such command: similar.{action}")),
        }
        Ok(Value::Null)
    }

    fn enabled(&self) -> bool {
        self.settings.with(|s| s.similar_tracks_enabled)
    }

    fn has_gpu(&self) -> bool {
        let adapter = self.gpu.get_or_init(|| {
            let name = similar_tracks::adapter_name();
            log::info!("similar tracks: graphics processor {name:?}");
            name
        });
        adapter.is_some()
    }

    fn state(&self) -> Answer {
        let s = similar_strings();
        let size = strings().size(MODEL.size);
        if self.enabled() && !self.has_gpu() {
            return Ok(
                json!({ "supported": true, "refusal": phone_text("similar_no_gpu", &[]),
                "size": size }),
            );
        }
        let running = lock(&self.running).is_some();
        let status = lock(&self.search).status().map_err(text_of)?;
        let fetching = self.jobs.progress(FETCHING).is_some();
        let phase = match status.phase {
            _ if fetching => {
                let arrived = strings().size(MODEL.arrived(&self.models));
                phone_text("model_fetching_t", &[&arrived, &size])
            }
            _ if self.unfit.load(Ordering::Relaxed) => s.gpu_failed.to_string(),
            Phase::Analysing if running => s.analysing.to_string(),
            Phase::LoadingModel if running => s.loading_model.to_string(),
            _ => String::new(),
        };
        let mut notes = Vec::new();
        if status.failed > 0 {
            notes.push(s.failed_count(status.failed));
        }
        if status.unreachable > 0 {
            notes.push(s.unreachable(status.unreachable));
        }
        if let Some(failure) = self.jobs.failure(FETCHING) {
            notes.push(failure);
        }
        Ok(json!({
            "supported": true,
            "size": size,
            "model": MODEL.is_in(&self.models),
            "fetching": fetching,
            "running": running,
            "phase": phase,
            "done": status.analysed,
            "total": status.total,
            "count": s.analysed(status.analysed, status.total),
            "left": status.analysed + status.failed < status.total
                && !self.unfit.load(Ordering::Relaxed),
            "notes": notes,
        }))
    }

    /// The listener has agreed to the download, on whatever network this is.
    fn fetch(&self) {
        let dir = self.models.clone();
        self.jobs.run(FETCHING, move |progress: &Progress| {
            let fetched = model_file::ensure(&dir, &|| progress.is_stopped());
            events::changed("similar");
            match fetched {
                Ok(_) | Err(EmbedError::Cancelled) => Ok(()),
                Err(error) => Err(phone_text("model_failed_t", &[&error.to_string()])),
            }
        });
    }

    /// One pass over what is not analysed yet, on this thread and the ones it starts, which
    /// inherit its priority.
    fn analyse(&self) -> Result<bool, String> {
        if !self.enabled() || !self.has_gpu() || self.unfit.load(Ordering::Relaxed) {
            return Ok(false);
        }
        // Fetching the model again would cost the listener data they have not agreed to.
        let free = |network: &Network| network.connection.link() == Link::Free;
        if !MODEL.is_in(&self.models) && !free(&self.network) {
            return Ok(false);
        }
        let saved = {
            let mut running = lock(&self.running);
            if running.is_some() {
                return Ok(false);
            }
            let network = Arc::clone(&self.network);
            let (analysis, saved) = Analysis::start(
                self.library.shared_repo(),
                self.network.media.clone(),
                self.models.clone(),
                &self.scratch,
                Options {
                    prepare_threads: PREPARE_THREADS,
                    servers: Arc::new(move || free(&network)),
                    once: true,
                },
            )
            .map_err(text_of)?;
            *lock(&self.search) = analysis.similar().clone();
            *running = Some(analysis);
            saved
        };
        events::changed("similar");
        let over = |running: &Option<Analysis>| running.as_ref().is_none_or(Analysis::is_over);
        while !over(&lock(&self.running)) {
            // Being stopped does not wake this: the results so far are being saved.
            if saved.recv_timeout(Duration::from_secs(1)).is_ok()
                && heard_genres(&self.settings.get()).is_some()
            {
                events::changed("genres");
            }
        }
        *lock(&self.running) = None;
        let status = lock(&self.search).status().map_err(text_of)?;
        if status.phase == Phase::GpuFailed {
            self.unfit.store(true, Ordering::Relaxed);
        }
        events::changed("similar");
        Ok(matches!(status.phase, Phase::GpuRetry | Phase::Stopped))
    }

    /// Ends the pass at the next track. What was analysed is kept.
    pub fn stop(&self) {
        *lock(&self.running) = None;
        events::changed("similar");
    }

    fn familiarity(&self) -> Familiarity {
        let chosen = self.settings.with(|s| s.similar_familiarity.clone());
        serde_json::from_value(Value::String(chosen)).unwrap_or_default()
    }

    fn radio(&self) -> Result<(), String> {
        let Some(seed) = self.player.queue().current() else {
            return Ok(());
        };
        let search = lock(&self.search).clone();
        let found = search.radio(&[seed.track], &[], self.familiarity(), random_seed());
        let picks = usable(found, false)?;
        let mut queue = self.player.queue();
        // Another track by now, which this would not go with.
        if queue.current() == Some(seed) {
            queue.follow_with(&picks, random_seed());
        }
        Ok(())
    }

    fn mix(&self) -> Result<(), String> {
        let plan = self.player.queue().mix_plan();
        if plan.anchors == 0 {
            return Ok(());
        }
        let spread = GAP.end() - GAP.start() + 1;
        let gaps: Vec<usize> = (0..plan.anchors)
            .map(|_| GAP.start() + random_seed() as usize % spread)
            .collect();
        let search = lock(&self.search).clone();
        let count = gaps.iter().sum();
        let found = search.mix(
            &plan.basis,
            &plan.keep,
            count,
            self.familiarity(),
            random_seed(),
        );
        let picks = usable(found, true)?;
        self.player.queue().mix_in(&plan, &picks, &gaps);
        Ok(())
    }

    /// The queue is over: go on with what sounds like the end of it, if that is wanted.
    fn go_on(&self) -> bool {
        if !self
            .settings
            .with(|s| s.similar_tracks_enabled && s.similar_autoplay)
        {
            return false;
        }
        let (revision, ids, seeds) = {
            let queue = self.player.queue();
            if self.player.stops_after_track(&queue) {
                return false;
            }
            let ids: Vec<i64> = queue.entries().iter().map(|entry| entry.track).collect();
            (queue.revision(), ids, queue.played_tail(SEEDS))
        };
        let search = lock(&self.search).clone();
        match search.radio(&seeds, &ids, self.familiarity(), random_seed()) {
            Ok(Some(picks)) => {
                let picks: Vec<i64> = picks.iter().map(|track| track.id).collect();
                let mut queue = self.player.queue();
                queue.revision() == revision && queue.go_on_with(&picks)
            }
            Ok(None) => false,
            Err(error) => {
                log::warn!("similar tracks: could not continue the queue: {error}");
                false
            }
        }
    }
}

fn usable(
    found: music_library::Result<Option<Vec<Track>>>,
    many: bool,
) -> Result<Vec<i64>, String> {
    let s = similar_strings();
    match found {
        Ok(Some(picks)) if !picks.is_empty() => Ok(picks.iter().map(|track| track.id).collect()),
        Ok(Some(_)) => Err(s.nothing_found.to_string()),
        Ok(None) if many => Err(s.queue_not_analysed.to_string()),
        Ok(None) => Err(s.not_analysed.to_string()),
        Err(error) => {
            log::error!("similar tracks: {error}");
            Err(s.failed.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use audio_embedding::EMBEDDING_VERSION;
    use music_library::{LibraryRepository, TrackAnalysis};
    use serde_json::json;

    use crate::commands::tests::Phone;
    use crate::queue::Source;
    use crate::stream::tests::write_ramp;

    /// The first two sound alike, the others like the opposite.
    const FILES: [&str; 4] = ["a.wav", "b.wav", "c.wav", "d.wav"];

    fn analysed(name: &str) -> (Phone, Vec<i64>) {
        let phone = Phone::new(name, &[]);
        for file in FILES {
            // Anything below a minute is taken for a skit.
            write_ramp(&phone.root.join(file), 8_000, 0, 8_000 * 61);
        }
        phone.scan(&FILES);
        let ids = phone.ids();
        let rows: Vec<_> = (ids.iter().enumerate())
            .map(|(n, &item_id)| {
                let mut vector = vec![0.; 1280];
                vector[0] = if n < 2 { 1. } else { -1. };
                vector[1] = 0.1 * n as f32;
                TrackAnalysis {
                    item_id,
                    vector,
                    styles: Vec::new(),
                    genres: Vec::new(),
                }
            })
            .collect();
        let repo = phone.app.library.repo();
        repo.save_embeddings(EMBEDDING_VERSION, &rows).unwrap();
        (phone, ids)
    }

    fn queued(phone: &Phone) -> Vec<i64> {
        let queue = phone.app.player.queue();
        queue.entries().iter().map(|entry| entry.track).collect()
    }

    #[test]
    fn a_radio_needs_an_analysed_track_and_keeps_it_playing() {
        let phone = Phone::new("similar-none", &["one.wav"]);
        let queue = || phone.app.player.queue();
        queue().replace(&phone.ids(), 0, false, Source::default());
        assert!(phone.call("similar.radio", json!({}))["error"].is_string());

        let (phone, ids) = analysed("similar-radio");
        let first = &ids[..1];
        (phone.app.player.queue()).replace(first, 0, false, Source::default());
        phone.done("similar.radio", json!({}));
        assert_eq!(queued(&phone), ids[..2]);
    }

    #[test]
    fn a_queue_goes_on_only_if_that_is_wanted() {
        let (phone, ids) = analysed("similar-go-on");
        let first = &ids[..1];
        (phone.app.player.queue()).replace(first, 0, false, Source::default());
        assert_eq!(phone.done("similar.go_on", json!({})), json!(false));
        let set = |key, on| phone.app.settings.set(key, json!(on));
        set("similar_tracks_enabled", true);
        set("similar_autoplay", false);
        assert_eq!(phone.done("similar.go_on", json!({})), json!(false));
        set("similar_autoplay", true);
        assert_eq!(phone.done("similar.go_on", json!({})), json!(true));
        assert_eq!(queued(&phone), ids[..2]);
        let current = phone.app.player.queue().current().unwrap();
        assert_eq!(current.track, ids[1]);
    }
}
