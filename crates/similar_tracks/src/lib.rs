use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};

use audio_embedding::EMBEDDING_VERSION;
use music_library::LibraryRepository;
use online::remote_media::RemoteMedia;

mod fetch;
pub mod genres;
mod mix;
mod neighbors;
mod pool;
mod radio;
mod rerank;
mod worker;

pub use audio_embedding_gpu::adapter_name;
pub use mix::GAP;
use neighbors::Neighbors;
pub use rerank::Familiarity;

/// How many of a queue's last tracks its continuation is searched from.
pub const SEEDS: usize = 5;

static INSTANCES: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone)]
pub struct SimilarTracks {
    shared: Arc<Shared>,
}

struct Shared {
    repo: Arc<dyn LibraryRepository>,
    neighbors: Neighbors,
    stop: AtomicBool,
    progress: Progress,
    saved: flume::Sender<()>,
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Idle = 0,
    LoadingModel = 1,
    Analysing = 2,
    NoModel = 3,
    Stopped = 4,
    NoGpu = 5,
    GpuFailed = 6,
    GpuRetry = 7,
}

const PHASES: [Phase; 8] = [
    Phase::Idle,
    Phase::LoadingModel,
    Phase::Analysing,
    Phase::NoModel,
    Phase::Stopped,
    Phase::NoGpu,
    Phase::GpuFailed,
    Phase::GpuRetry,
];

#[derive(Default)]
struct Progress {
    phase: AtomicU8,
    failed: AtomicUsize,
    unreachable: AtomicUsize,
    over: AtomicBool,
}

impl Progress {
    fn set_phase(&self, phase: Phase) {
        self.phase.store(phase as u8, Ordering::Relaxed);
    }

    fn phase(&self) -> Phase {
        PHASES
            .get(self.phase.load(Ordering::Relaxed) as usize)
            .copied()
            .unwrap_or(Phase::Idle)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status {
    pub phase: Phase,
    pub analysed: usize,
    pub total: usize,
    pub failed: usize,
    pub unreachable: usize,
}

impl SimilarTracks {
    /// To search what was analysed before, without analysing anything now.
    pub fn new(repo: Arc<dyn LibraryRepository>) -> Self {
        Self {
            shared: Arc::new(Shared {
                repo,
                neighbors: Neighbors::default(),
                stop: AtomicBool::new(false),
                progress: Progress::default(),
                saved: flume::bounded(1).0,
            }),
        }
    }

    pub fn status(&self) -> music_library::Result<Status> {
        let (analysed, total) = self.shared.repo.embedding_coverage(EMBEDDING_VERSION)?;
        let progress = &self.shared.progress;
        Ok(Status {
            phase: progress.phase(),
            analysed,
            total,
            failed: progress.failed.load(Ordering::Relaxed),
            unreachable: progress.unreachable.load(Ordering::Relaxed),
        })
    }
}

/// How much of the machine a pass may use.
pub struct Options {
    pub prepare_threads: usize,
    /// Whether tracks may be fetched from servers now, asked at the start of a pass.
    pub servers: Arc<dyn Fn() -> bool + Send + Sync>,
    /// The thread is over after one pass instead of waiting for the next.
    pub once: bool,
}

impl Default for Options {
    fn default() -> Self {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        Self {
            prepare_threads: worker::prepare_threads(cores),
            servers: Arc::new(|| true),
            once: false,
        }
    }
}

/// The thread that analyses. Dropping it ends the pass at the next track.
pub struct Analysis {
    similar: SimilarTracks,
    requests: flume::Sender<()>,
}

impl Analysis {
    /// Starts with a pass. The receiver hears when results were saved, and with
    /// [`Options::once`] also when the thread is over.
    pub fn start(
        repo: Arc<dyn LibraryRepository>,
        remote_media: RemoteMedia,
        model_dir: PathBuf,
        scratch_root: &Path,
        options: Options,
    ) -> std::io::Result<(Self, flume::Receiver<()>)> {
        let scratch_dir = scratch_root.join(format!(
            "{}-{}",
            std::process::id(),
            INSTANCES.fetch_add(1, Ordering::Relaxed)
        ));
        let (saved, announcements) = flume::bounded(1);
        let shared = Arc::new(Shared {
            repo,
            neighbors: Neighbors::default(),
            stop: AtomicBool::new(false),
            progress: Progress::default(),
            saved,
        });
        let (requests, inbox) = flume::bounded(1);
        let _ = requests.try_send(());
        worker::spawn(
            shared.clone(),
            remote_media,
            model_dir,
            scratch_dir,
            options,
            inbox,
        )?;
        let similar = SimilarTracks { shared };
        Ok((Self { similar, requests }, announcements))
    }

    pub fn similar(&self) -> &SimilarTracks {
        &self.similar
    }

    pub fn is_over(&self) -> bool {
        self.similar.shared.progress.over.load(Ordering::Relaxed)
    }

    /// Another pass, once the one that may be running is over.
    pub fn request_pass(&self) {
        let _ = self.requests.try_send(());
    }
}

impl Drop for Analysis {
    fn drop(&mut self) {
        self.similar.shared.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
fn analyses(rows: &[(i64, Vec<f32>)]) -> Vec<music_library::TrackAnalysis> {
    rows.iter()
        .map(|(item_id, vector)| music_library::TrackAnalysis {
            item_id: *item_id,
            vector: vector.clone(),
            styles: Vec::new(),
            genres: Vec::new(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_phase_reads_back_as_itself() {
        let progress = Progress::default();
        assert_eq!(progress.phase(), Phase::Idle);
        for phase in PHASES {
            progress.set_phase(phase);
            assert_eq!(progress.phase(), phase);
        }
    }
}
