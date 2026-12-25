//! Work that takes long enough to be watched and stopped: filling the cache, moving an
//! album, looking for covers, waiting for a sign-in.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use crate::app::lock;
use crate::events;

#[derive(Default)]
pub struct Progress {
    done: AtomicU64,
    total: AtomicU64,
    stop: AtomicBool,
}

impl Progress {
    pub fn expect(&self, total: u64) {
        self.total.store(total, Ordering::Relaxed);
        events::changed("jobs");
    }

    pub fn advance(&self, by: u64) {
        self.done.fetch_add(by, Ordering::Relaxed);
        events::changed("jobs");
    }

    /// Like [`Self::advance`], for who counts itself. Tells of it only once per percent.
    pub fn reached(&self, done: u64) {
        let (before, total) = (self.done.swap(done, Ordering::Relaxed), self.of().1.max(1));
        if before * 100 / total != done * 100 / total {
            events::changed("jobs");
        }
    }

    pub fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    pub fn stop_flag(&self) -> &AtomicBool {
        &self.stop
    }

    pub fn of(&self) -> (u64, u64) {
        (
            self.done.load(Ordering::Relaxed),
            self.total.load(Ordering::Relaxed),
        )
    }
}

/// One job per name at a time.
#[derive(Default, Clone)]
pub struct Jobs {
    running: Arc<Mutex<HashMap<String, Arc<Progress>>>>,
    /// Why the last one of a name failed.
    failures: Arc<Mutex<HashMap<String, String>>>,
}

impl Jobs {
    /// Run `work` in the background. `false` if a job of this name is at it.
    pub fn run(
        &self,
        name: &str,
        work: impl FnOnce(&Progress) -> Result<(), String> + Send + 'static,
    ) -> bool {
        let progress = Arc::new(Progress::default());
        {
            let mut running = lock(&self.running);
            if running.contains_key(name) {
                return false;
            }
            running.insert(name.to_string(), Arc::clone(&progress));
        }
        lock(&self.failures).remove(name);
        events::changed("jobs");
        let (jobs, name) = (self.clone(), name.to_string());
        net_runtime::handle().spawn_blocking(move || {
            let _over = Over(&jobs, &name);
            if let Err(error) = work(&progress)
                && !progress.is_stopped()
            {
                log::warn!("{name}: {error}");
                lock(&jobs.failures).insert(name.clone(), error);
            }
        });
        true
    }

    pub fn stop(&self, name: &str) {
        if let Some(job) = lock(&self.running).get(name) {
            job.stop.store(true, Ordering::Relaxed);
        }
    }

    pub fn progress(&self, name: &str) -> Option<(u64, u64)> {
        lock(&self.running).get(name).map(|job| job.of())
    }

    /// Those whose name begins with one of `kinds`, with how far they are.
    pub fn of_kinds(&self, kinds: &[&str]) -> Vec<(String, (u64, u64))> {
        let running = lock(&self.running);
        let wanted = running
            .iter()
            .filter(|(name, _)| kinds.iter().any(|kind| name.starts_with(kind)));
        wanted.map(|(name, job)| (name.clone(), job.of())).collect()
    }

    pub fn failure(&self, name: &str) -> Option<String> {
        lock(&self.failures).get(name).cloned()
    }

    pub fn state(&self, name: &str) -> Value {
        json!({
            "running": self.progress(name).is_some(),
            "failure": self.failure(name),
        })
    }
}

/// Takes a job off the list, also when it panics.
struct Over<'a>(&'a Jobs, &'a str);

impl Drop for Over<'_> {
    fn drop(&mut self) {
        lock(&self.0.running).remove(self.1);
        events::changed("jobs");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn a_job_runs_once_at_a_time_and_says_why_it_failed() {
        let jobs = Jobs::default();
        let (go, wait) = channel::<()>();
        assert!(jobs.run("move", move |progress| {
            progress.expect(10);
            progress.advance(4);
            wait.recv().unwrap();
            Err("no room".into())
        }));
        assert!(!jobs.run("move", |_| Ok(())));
        while jobs.progress("move") != Some((4, 10)) {
            std::thread::yield_now();
        }
        go.send(()).unwrap();
        while jobs.progress("move").is_some() {
            std::thread::yield_now();
        }
        assert_eq!(jobs.failure("move").as_deref(), Some("no room"));
    }

    #[test]
    fn a_job_that_was_stopped_has_not_failed() {
        let jobs = Jobs::default();
        jobs.run("covers", |progress| {
            while !progress.is_stopped() {
                std::thread::yield_now();
            }
            Err("stopped".into())
        });
        jobs.stop("covers");
        while jobs.progress("covers").is_some() {
            std::thread::yield_now();
        }
        assert_eq!(jobs.failure("covers"), None);
    }
}
