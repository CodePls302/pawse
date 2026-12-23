//! The play queue: an order of tracks, where playback is in it, and what follows.

use std::hash::{BuildHasher, Hasher};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

impl Repeat {
    pub fn from_code(code: i32) -> Self {
        match code {
            1 => Repeat::All,
            2 => Repeat::One,
            _ => Repeat::Off,
        }
    }

    pub fn code(self) -> i32 {
        match self {
            Repeat::Off => 0,
            Repeat::All => 1,
            Repeat::One => 2,
        }
    }
}

/// One slot of the queue. `uid` tells two slots holding the same track apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub uid: u32,
    pub track: i64,
}

#[derive(Debug, Default)]
pub struct Queue {
    entries: Vec<Entry>,
    /// The uids in the order they were queued, kept while shuffled so that turning
    /// shuffle off puts the queue back.
    natural: Option<Vec<u32>>,
    position: usize,
    repeat: Repeat,
    last_uid: u32,
    revision: u32,
}

impl Queue {
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn position(&self) -> usize {
        self.position
    }

    pub fn current(&self) -> Option<Entry> {
        self.entries.get(self.position).copied()
    }

    pub fn is_shuffled(&self) -> bool {
        self.natural.is_some()
    }

    pub fn repeat(&self) -> Repeat {
        self.repeat
    }

    pub fn set_repeat(&mut self, repeat: Repeat) {
        self.repeat = repeat;
    }

    /// Bumped whenever the order or the contents change, so a view knows to reload.
    pub fn revision(&self) -> u32 {
        self.revision
    }

    fn entry(&mut self, track: i64) -> Entry {
        self.last_uid = self.last_uid.wrapping_add(1);
        Entry {
            uid: self.last_uid,
            track,
        }
    }

    pub fn replace(&mut self, tracks: &[i64], start: usize, shuffle: bool) {
        self.entries = tracks.iter().map(|&track| self.entry(track)).collect();
        self.position = start.min(self.entries.len().saturating_sub(1));
        self.natural = None;
        self.revision += 1;
        if shuffle {
            self.set_shuffle(true, random_seed());
        }
    }

    pub fn find(&self, uid: u32) -> Option<usize> {
        self.entries.iter().position(|entry| entry.uid == uid)
    }

    pub fn select(&mut self, index: usize) -> bool {
        let found = index < self.entries.len();
        if found {
            self.position = index;
        }
        found
    }

    /// The slot played when `uid` runs out by itself.
    pub fn after(&self, uid: u32) -> Option<Entry> {
        let index = self.find(uid)?;
        if self.repeat == Repeat::One {
            return self.entries.get(index).copied();
        }
        self.step_from(index)
    }

    fn step_from(&self, index: usize) -> Option<Entry> {
        self.entries
            .get(index + 1)
            .or_else(|| self.entries.first().filter(|_| self.repeat != Repeat::Off))
            .copied()
    }

    /// Move to the next slot because the listener asked: repeat-one does not hold here.
    pub fn skip_next(&mut self) -> bool {
        match self.step_from(self.position) {
            Some(entry) => {
                self.position = self.find(entry.uid).unwrap_or(0);
                true
            }
            None => false,
        }
    }

    pub fn skip_previous(&mut self) -> bool {
        if self.position > 0 {
            self.position -= 1;
        } else if self.repeat != Repeat::Off && !self.entries.is_empty() {
            self.position = self.entries.len() - 1;
        } else {
            return false;
        }
        true
    }

    pub fn append(&mut self, tracks: &[i64]) {
        self.insert(self.entries.len(), tracks);
    }

    pub fn play_next(&mut self, tracks: &[i64]) {
        self.insert(self.position + 1, tracks);
    }

    fn insert(&mut self, at: usize, tracks: &[i64]) {
        let at = at.min(self.entries.len());
        let added: Vec<Entry> = tracks.iter().map(|&track| self.entry(track)).collect();
        if let Some(natural) = &mut self.natural {
            let slot = at
                .checked_sub(1)
                .filter(|_| at < self.entries.len())
                .and_then(|before| {
                    let uid = self.entries[before].uid;
                    natural.iter().position(|&known| known == uid)
                })
                .map_or(natural.len(), |index| index + 1);
            natural.splice(slot..slot, added.iter().map(|entry| entry.uid));
        }
        self.entries.splice(at..at, added);
        self.revision += 1;
    }

    /// Drop one slot. Returns whether it was the current one.
    pub fn remove(&mut self, index: usize) -> bool {
        if index >= self.entries.len() {
            return false;
        }
        let removed = self.entries.remove(index);
        if let Some(natural) = &mut self.natural {
            natural.retain(|&uid| uid != removed.uid);
        }
        let was_current = index == self.position;
        if index < self.position {
            self.position -= 1;
        }
        if self.position >= self.entries.len() {
            self.position = 0;
        }
        self.revision += 1;
        was_current
    }

    pub fn move_entry(&mut self, from: usize, to: usize) {
        if from >= self.entries.len() || to >= self.entries.len() || from == to {
            return;
        }
        let current = self.current().map(|entry| entry.uid);
        let entry = self.entries.remove(from);
        self.entries.insert(to, entry);
        if let Some(index) = current.and_then(|uid| self.find(uid)) {
            self.position = index;
        }
        self.revision += 1;
    }

    /// Drop tracks the library no longer has.
    pub fn retain(&mut self, known: impl Fn(i64) -> bool) {
        let before = self.entries.len();
        let current = self.current().map(|entry| entry.uid);
        self.entries.retain(|entry| known(entry.track));
        if self.entries.len() == before {
            return;
        }
        let entries = &self.entries;
        if let Some(natural) = &mut self.natural {
            natural.retain(|uid| entries.iter().any(|entry| entry.uid == *uid));
        }
        self.position = current.and_then(|uid| self.find(uid)).unwrap_or(0);
        self.revision += 1;
    }

    pub fn set_shuffle(&mut self, on: bool, seed: u64) {
        if on == self.is_shuffled() {
            return;
        }
        let current = self.current().map(|entry| entry.uid);
        if on {
            self.natural = Some(self.entries.iter().map(|entry| entry.uid).collect());
            if !self.entries.is_empty() {
                self.entries.swap(0, self.position);
                shuffle(&mut self.entries[1..], seed);
            }
            self.position = 0;
        } else if let Some(natural) = self.natural.take() {
            let mut ordered = Vec::with_capacity(self.entries.len());
            for uid in natural {
                ordered.extend(self.entries.iter().find(|entry| entry.uid == uid).copied());
            }
            self.entries = ordered;
            self.position = current.and_then(|uid| self.find(uid)).unwrap_or(0);
        }
        self.revision += 1;
    }

    /// `position repeat;tracks;natural order as indices` — enough to rebuild the queue.
    pub fn save(&self) -> String {
        let join = |values: Vec<String>| values.join(",");
        let tracks = join(self.entries.iter().map(|e| e.track.to_string()).collect());
        let natural = self.natural.as_ref().map_or(String::new(), |natural| {
            join(
                natural
                    .iter()
                    .filter_map(|&uid| self.find(uid))
                    .map(|index| index.to_string())
                    .collect(),
            )
        });
        format!(
            "{} {};{tracks};{natural}",
            self.position,
            self.repeat.code()
        )
    }

    pub fn restore(saved: &str) -> Option<Self> {
        fn numbers<T: std::str::FromStr>(list: &str) -> Option<Vec<T>> {
            list.split(',')
                .filter(|value| !value.is_empty())
                .map(|value| value.parse().ok())
                .collect()
        }
        let mut parts = saved.split(';');
        let (position, repeat) = parts.next()?.split_once(' ')?;
        let tracks: Vec<i64> = numbers(parts.next()?)?;
        let order: Vec<usize> = numbers(parts.next()?)?;
        let mut queue = Queue::default();
        queue.replace(&tracks, position.parse().ok()?, false);
        queue.repeat = Repeat::from_code(repeat.parse().ok()?);
        let mut seen = order.clone();
        seen.sort_unstable();
        if !order.is_empty() && seen.into_iter().eq(0..tracks.len()) {
            queue.natural = Some(order.iter().map(|&i| queue.entries[i].uid).collect());
        }
        Some(queue)
    }
}

pub fn random_seed() -> u64 {
    std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish()
}

fn shuffle<T>(items: &mut [T], seed: u64) {
    let mut state = seed | 1;
    for i in (1..items.len()).rev() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        items.swap(i, (state % (i as u64 + 1)) as usize);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    fn queue(tracks: &[i64], start: usize) -> Queue {
        let mut queue = Queue::default();
        queue.replace(tracks, start, false);
        queue
    }

    fn tracks(queue: &Queue) -> Vec<i64> {
        queue.entries().iter().map(|entry| entry.track).collect()
    }

    #[rstest]
    #[case::off_middle(Repeat::Off, 1, Some(30))]
    #[case::off_end(Repeat::Off, 2, None)]
    #[case::all_end(Repeat::All, 2, Some(10))]
    #[case::one(Repeat::One, 1, Some(20))]
    fn what_follows_a_finished_track(
        #[case] repeat: Repeat,
        #[case] at: usize,
        #[case] expected: Option<i64>,
    ) {
        let mut queue = queue(&[10, 20, 30], at);
        queue.set_repeat(repeat);
        let uid = queue.current().unwrap().uid;
        assert_eq!(queue.after(uid).map(|entry| entry.track), expected);
    }

    #[test]
    fn asking_for_the_next_track_leaves_repeat_one() {
        let mut queue = queue(&[10, 20], 0);
        queue.set_repeat(Repeat::One);
        assert!(queue.skip_next());
        assert_eq!(queue.current().unwrap().track, 20);
    }

    #[test]
    fn shuffle_keeps_the_current_track_and_comes_undone() {
        let all: Vec<i64> = (0..50).collect();
        let mut queue = queue(&all, 17);
        queue.set_shuffle(true, 99);
        assert_eq!(queue.position(), 0);
        assert_eq!(queue.current().unwrap().track, 17);
        assert_ne!(tracks(&queue), all);
        let mut sorted = tracks(&queue);
        sorted.sort_unstable();
        assert_eq!(sorted, all);

        assert!(queue.skip_next());
        let playing = queue.current().unwrap().track;
        queue.set_shuffle(false, 0);
        assert_eq!(tracks(&queue), all);
        assert_eq!(queue.current().unwrap().track, playing);
    }

    #[test]
    fn a_track_queued_while_shuffled_stays_behind_its_neighbour() {
        let mut queue = queue(&[1, 2, 3, 4], 1);
        queue.set_shuffle(true, 5);
        queue.play_next(&[99]);
        assert_eq!(tracks(&queue)[..2], [2, 99]);
        queue.append(&[100]);
        queue.set_shuffle(false, 0);
        assert_eq!(tracks(&queue), [1, 2, 99, 3, 4, 100]);
    }

    #[rstest]
    #[case::before(0, false, 30)]
    #[case::after(3, false, 30)]
    #[case::current(2, true, 40)]
    fn removing_keeps_the_place(#[case] index: usize, #[case] current: bool, #[case] now: i64) {
        let mut queue = queue(&[10, 20, 30, 40], 2);
        assert_eq!(queue.remove(index), current);
        assert_eq!(queue.current().unwrap().track, now);
    }

    #[test]
    fn moving_a_track_follows_the_current_one() {
        let mut queue = queue(&[10, 20, 30, 40], 1);
        queue.move_entry(3, 0);
        assert_eq!(tracks(&queue), [40, 10, 20, 30]);
        assert_eq!(queue.current().unwrap().track, 20);
    }

    #[test]
    fn a_vanished_track_leaves_the_queue() {
        let mut queue = queue(&[10, 20, 30], 2);
        queue.retain(|track| track != 10);
        assert_eq!(tracks(&queue), [20, 30]);
        assert_eq!(queue.current().unwrap().track, 30);
    }

    #[test]
    fn a_shuffled_queue_survives_a_restart() {
        let mut queue = queue(&[10, 20, 30, 40, 50], 3);
        queue.set_repeat(Repeat::All);
        queue.set_shuffle(true, 7);
        queue.skip_next();
        let mut restored = Queue::restore(&queue.save()).unwrap();
        assert_eq!(tracks(&restored), tracks(&queue));
        assert_eq!(restored.position(), 1);
        assert_eq!(restored.repeat(), Repeat::All);
        restored.set_shuffle(false, 0);
        assert_eq!(tracks(&restored), [10, 20, 30, 40, 50]);
    }

    #[rstest]
    #[case("")]
    #[case("x")]
    #[case("0 0;1,b;")]
    fn a_damaged_session_is_ignored(#[case] saved: &str) {
        assert!(Queue::restore(saved).is_none());
    }
}
