use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use music_library::{LibraryRepository, Track};

use crate::remote_media::RemoteMedia;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FillPlan {
    pub files: Vec<PathBuf>,
    pub sizes: Vec<u64>,
}

impl FillPlan {
    pub fn total(&self) -> u64 {
        self.sizes.iter().sum()
    }

    pub fn fitting(&self, limit: u64) -> usize {
        fitting_prefix(&self.sizes, limit)
    }

    pub fn entries(&self, count: usize) -> Vec<(PathBuf, u64)> {
        self.files
            .iter()
            .cloned()
            .zip(self.sizes.iter().copied())
            .take(count)
            .collect()
    }
}

pub fn fitting_prefix(sizes: &[u64], limit: u64) -> usize {
    let mut used = 0u64;
    sizes
        .iter()
        .take_while(|size| {
            used = used.saturating_add(**size);
            used <= limit
        })
        .count()
}

pub fn missing_files<'a>(
    tracks: impl IntoIterator<Item = &'a Track>,
    media: &RemoteMedia,
) -> Vec<(i64, String, PathBuf)> {
    let mut seen = HashSet::new();
    tracks
        .into_iter()
        .filter_map(|track| Some((track.remote()?, PathBuf::from(&track.path))))
        .filter(|(_, path)| seen.insert(path.clone()))
        .filter(|(_, path)| !media.is_cached(path))
        .map(|(reference, path)| (reference.source_id, reference.key, path))
        .collect()
}

pub fn has_missing<'a>(tracks: impl IntoIterator<Item = &'a Track>, media: &RemoteMedia) -> bool {
    !missing_files(tracks, media).is_empty()
}

pub fn plan(tracks: &[Track], media: &RemoteMedia, repo: &dyn LibraryRepository) -> FillPlan {
    let missing = missing_files(tracks, media);
    let mut keys: HashMap<i64, Vec<String>> = HashMap::new();
    for (source_id, key, _) in &missing {
        keys.entry(*source_id).or_default().push(key.clone());
    }
    let sizes: HashMap<(i64, String), i64> = keys
        .into_iter()
        .flat_map(|(source_id, keys)| {
            repo.remote_file_sizes(source_id, &keys)
                .unwrap_or_default()
                .into_iter()
                .map(move |(key, size)| ((source_id, key), size))
        })
        .collect();
    let mut plan = FillPlan::default();
    for (source_id, key, path) in missing {
        let size = sizes.get(&(source_id, key)).copied().unwrap_or(0).max(0) as u64;
        plan.files.push(path);
        plan.sizes.push(size);
    }
    plan
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FillProgress {
    pub done_bytes: u64,
    pub total_bytes: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_files_that_fit_the_limit_are_taken_in_order() {
        assert_eq!(fitting_prefix(&[], 10), 0);
        assert_eq!(fitting_prefix(&[3, 3, 3], 10), 3);
        assert_eq!(fitting_prefix(&[4, 4, 4], 10), 2);
        assert_eq!(fitting_prefix(&[11, 1], 10), 0);
        assert_eq!(fitting_prefix(&[5, 5], 10), 2);
    }
}
