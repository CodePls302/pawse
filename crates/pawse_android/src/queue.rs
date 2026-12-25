//! The play queue: an order of tracks, where playback is in it, and what follows.

use std::collections::HashSet;
use std::hash::{BuildHasher, Hasher};

use app_core::queue::{QueueSource, RepeatMode};

pub fn repeat_from_code(code: i32) -> RepeatMode {
    match code {
        1 => RepeatMode::All,
        2 => RepeatMode::One,
        3 => RepeatMode::StopAfterTrack,
        _ => RepeatMode::Off,
    }
}

pub fn repeat_code(repeat: RepeatMode) -> i32 {
    match repeat {
        RepeatMode::Off => 0,
        RepeatMode::All => 1,
        RepeatMode::One => 2,
        RepeatMode::StopAfterTrack => 3,
    }
}

/// One slot of the queue. `uid` tells two slots holding the same track apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub uid: u32,
    pub track: i64,
}

/// What the queue was filled from. The name is shown above what is left of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Source {
    pub kind: QueueSource,
    pub name: String,
}

#[derive(Debug, Default)]
pub struct Queue {
    entries: Vec<Entry>,
    /// The uids in the order they were queued, kept while shuffled so that turning
    /// shuffle off puts the queue back.
    natural: Option<Vec<u32>>,
    position: usize,
    /// How many tracks right behind the current one were queued by hand and are yet to
    /// play. What was playing before goes on after them.
    queued: usize,
    /// Changed by hand since it was filled, so replacing it loses something.
    custom: bool,
    source: Source,
    repeat: RepeatMode,
    last_uid: u32,
    revision: u32,
    /// The tracks that were current last, the latest at the end.
    heard: Vec<i64>,
    /// The uids of what was mixed in.
    mixed: HashSet<u32>,
}

const HEARD_KEPT: usize = 16;

/// What to look for to mix it into the queue, see [`Queue::mix_in`].
#[derive(Debug, PartialEq, Eq)]
pub struct MixPlan {
    /// The queue's own tracks, which the mix should sound like.
    pub basis: Vec<i64>,
    /// Everything that stays in the queue.
    pub keep: Vec<i64>,
    /// After how many tracks something is put.
    pub anchors: usize,
    /// The queue this was made for.
    pub revision: u32,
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

    pub fn queued(&self) -> usize {
        self.queued
    }

    pub fn is_custom(&self) -> bool {
        self.custom
    }

    pub fn source(&self) -> &Source {
        &self.source
    }

    pub fn is_shuffled(&self) -> bool {
        self.natural.is_some()
    }

    pub fn repeat(&self) -> RepeatMode {
        self.repeat
    }

    pub fn set_repeat(&mut self, repeat: RepeatMode) {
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

    pub fn replace(&mut self, tracks: &[i64], start: usize, shuffle: bool, source: Source) {
        self.entries = tracks.iter().map(|&track| self.entry(track)).collect();
        self.position = start.min(self.entries.len().saturating_sub(1));
        self.natural = None;
        self.queued = 0;
        self.custom = false;
        self.source = source;
        self.revision += 1;
        self.heard.clear();
        self.mixed.clear();
        self.note_current();
        if shuffle {
            self.set_shuffle(true, random_seed());
        }
    }

    /// Follow a playlist that changed while it plays: its new tracks, the same current one
    /// and what was queued by hand.
    pub fn refresh(&mut self, tracks: &[i64], seed: u64) {
        let Some(current) = self.current() else {
            return;
        };
        let queued = self.entries[self.position + 1..][..self.queued].to_vec();
        let Some(at) = tracks.iter().position(|&track| track == current.track) else {
            return;
        };
        let shuffled = self.natural.take().is_some();
        let mut entries: Vec<Entry> = tracks.iter().map(|&track| self.entry(track)).collect();
        entries[at] = current;
        entries.splice(at + 1..at + 1, queued);
        self.entries = entries;
        self.position = at;
        self.custom = self.queued > 0;
        self.revision += 1;
        if shuffled {
            self.set_shuffle(true, seed);
        }
    }

    pub fn find(&self, uid: u32) -> Option<usize> {
        self.entries.iter().position(|entry| entry.uid == uid)
    }

    pub fn select(&mut self, index: usize) -> bool {
        if index >= self.entries.len() {
            return false;
        }
        let last_queued = self.position + self.queued;
        if index != self.position {
            self.queued = if index > self.position {
                last_queued.saturating_sub(index)
            } else {
                0
            };
            self.revision += 1;
        }
        self.position = index;
        self.note_current();
        true
    }

    fn note_current(&mut self) {
        let Some(current) = self.current() else {
            return;
        };
        if self.heard.last() != Some(&current.track) {
            self.heard.push(current.track);
            if self.heard.len() > HEARD_KEPT {
                self.heard.remove(0);
            }
        }
    }

    /// The last `count` different tracks that were current, the latest at the end.
    pub fn played_tail(&self, count: usize) -> Vec<i64> {
        let mut tail: Vec<i64> = Vec::with_capacity(count);
        for &track in self.heard.iter().rev() {
            if tail.len() == count {
                break;
            }
            if !tail.contains(&track) {
                tail.push(track);
            }
        }
        tail.reverse();
        tail
    }

    /// Put `tracks` in the place of everything but the current one, which goes on playing.
    pub fn follow_with(&mut self, tracks: &[i64], seed: u64) {
        let Some(current) = self.current() else {
            return;
        };
        let shuffled = self.is_shuffled();
        self.replace(tracks, 0, false, Source::default());
        self.entries.insert(0, current);
        self.heard = vec![current.track];
        if shuffled {
            self.set_shuffle(true, seed);
        }
    }

    /// Go on behind the last track with `tracks`, and move to the first of them.
    pub fn go_on_with(&mut self, tracks: &[i64]) -> bool {
        if tracks.is_empty() || self.entries.is_empty() {
            return false;
        }
        let first = self.entries.len();
        self.insert(first, tracks);
        self.source = Source::default();
        self.queued = 0;
        self.select(first)
    }

    /// Mixed tracks go behind this one and those after it: not in between what was queued by
    /// hand.
    fn first_anchor(&self) -> usize {
        self.position + self.queued
    }

    pub fn mix_plan(&self) -> MixPlan {
        let first = self.first_anchor();
        let stays = |(at, entry): &(usize, &Entry)| *at <= first || !self.is_mixed(entry);
        let kept: Vec<(usize, &Entry)> = self.entries.iter().enumerate().filter(stays).collect();
        MixPlan {
            basis: (kept.iter())
                .filter(|(_, entry)| !self.is_mixed(entry))
                .map(|(_, entry)| entry.track)
                .collect(),
            keep: kept.iter().map(|(_, entry)| entry.track).collect(),
            anchors: kept.iter().filter(|(at, _)| *at >= first).count(),
            revision: self.revision,
        }
    }

    fn is_mixed(&self, entry: &Entry) -> bool {
        self.mixed.contains(&entry.uid)
    }

    /// Put `gaps[n]` of `picks` behind the nth anchor of the plan, in place of what was
    /// mixed in before and has not been played. `false` if the queue changed meanwhile.
    pub fn mix_in(&mut self, plan: &MixPlan, picks: &[i64], gaps: &[usize]) -> bool {
        if plan.revision != self.revision {
            return false;
        }
        let first = self.first_anchor();
        for at in (first + 1..self.entries.len()).rev() {
            let uid = self.entries[at].uid;
            if self.mixed.remove(&uid) {
                self.entries.remove(at);
                if let Some(natural) = &mut self.natural {
                    natural.retain(|&known| known != uid);
                }
            }
        }
        let mut picks = picks;
        let mut at = first;
        for &gap in gaps {
            let (block, rest) = picks.split_at(gap.min(picks.len()));
            picks = rest;
            self.insert(at + 1, block);
            let added = self.entries.iter().skip(at + 1).take(block.len());
            self.mixed.extend(added.map(|entry| entry.uid));
            at += 1 + block.len();
        }
        self.source = Source::default();
        self.revision += 1;
        true
    }

    /// The slot played when `uid` runs out by itself.
    pub fn after(&self, uid: u32) -> Option<Entry> {
        let index = self.find(uid)?;
        if self.repeat == RepeatMode::One {
            return self.entries.get(index).copied();
        }
        self.step_from(index)
    }

    fn step_from(&self, index: usize) -> Option<Entry> {
        let around = matches!(self.repeat, RepeatMode::All | RepeatMode::One);
        self.entries
            .get(index + 1)
            .or_else(|| self.entries.first().filter(|_| around))
            .copied()
    }

    /// Move to the next slot because the listener asked: repeat-one does not hold here.
    pub fn skip_next(&mut self) -> bool {
        match self.step_from(self.position) {
            Some(entry) => {
                let index = self.find(entry.uid).unwrap_or(0);
                self.select(index)
            }
            None => false,
        }
    }

    pub fn skip_previous(&mut self) -> bool {
        if self.position > 0 {
            self.select(self.position - 1)
        } else if matches!(self.repeat, RepeatMode::All | RepeatMode::One)
            && !self.entries.is_empty()
        {
            self.select(self.entries.len() - 1)
        } else {
            false
        }
    }

    /// Queue tracks by hand: behind the ones queued before, or right behind the current
    /// track. `unique` leaves out what is in the queue already. Returns how many went in.
    pub fn enqueue(&mut self, tracks: &[i64], next: bool, unique: bool) -> usize {
        let mut fresh = Vec::with_capacity(tracks.len());
        for &track in tracks {
            let known =
                fresh.contains(&track) || self.entries.iter().any(|entry| entry.track == track);
            if !(unique && known) {
                fresh.push(track);
            }
        }
        if fresh.is_empty() {
            return 0;
        }
        let playing = !self.entries.is_empty();
        let ahead = if next { 0 } else { self.queued };
        self.insert(self.position + 1 + ahead, &fresh);
        if playing {
            self.queued += fresh.len();
        } else {
            self.source = Source::default();
        }
        self.custom = true;
        fresh.len()
    }

    fn insert(&mut self, at: usize, tracks: &[i64]) {
        let at = at.min(self.entries.len());
        let added: Vec<Entry> = tracks.iter().map(|&track| self.entry(track)).collect();
        if let Some(natural) = &mut self.natural {
            let slot = at
                .checked_sub(1)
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
        if index >= self.position && index <= self.position + self.queued {
            self.queued = self.queued.saturating_sub(1);
        }
        if index < self.position {
            self.position -= 1;
        }
        if self.position >= self.entries.len() {
            self.position = 0;
            self.queued = 0;
        }
        self.custom = !self.entries.is_empty();
        self.revision += 1;
        was_current
    }

    pub fn move_entry(&mut self, from: usize, to: usize) {
        if from >= self.entries.len() || to >= self.entries.len() || from == to {
            return;
        }
        let before = self.position;
        let playing = self.entries[before].uid;
        let was_queued = from > before && from <= before + self.queued;
        let entry = self.entries.remove(from);
        self.entries.insert(to, entry);
        self.position = self.find(playing).unwrap_or(0);
        let lands_in = |current: usize| to > current && to <= current + self.queued;
        self.queued = if from == before {
            if lands_in(before) {
                before + self.queued - to
            } else {
                0
            }
        } else if lands_in(self.position) {
            self.queued + usize::from(!was_queued)
        } else {
            self.queued - usize::from(was_queued)
        };
        self.custom = true;
        self.revision += 1;
    }

    /// Drop tracks the library no longer has.
    pub fn retain(&mut self, known: impl Fn(i64) -> bool) {
        let before = self.entries.len();
        let current = self.current().map(|entry| entry.uid);
        let queued: Vec<u32> = (self.entries.iter().skip(self.position + 1))
            .take(self.queued)
            .map(|entry| entry.uid)
            .collect();
        self.entries.retain(|entry| known(entry.track));
        if self.entries.len() == before {
            return;
        }
        let entries = &self.entries;
        if let Some(natural) = &mut self.natural {
            natural.retain(|uid| entries.iter().any(|entry| entry.uid == *uid));
        }
        let place = current.and_then(|uid| self.find(uid));
        self.position = place.unwrap_or(0);
        self.queued = match place {
            Some(_) => queued
                .iter()
                .filter(|&&uid| self.find(uid).is_some())
                .count(),
            None => 0,
        };
        self.revision += 1;
    }

    pub fn set_shuffle(&mut self, on: bool, seed: u64) {
        if on == self.is_shuffled() {
            return;
        }
        let current = self.current();
        if on {
            self.natural = Some(self.entries.iter().map(|entry| entry.uid).collect());
            if let Some(current) = current {
                let kept = 1 + self.queued;
                let mut rest = self.entries.split_off(self.position + kept);
                let mut head = self.entries.split_off(self.position);
                rest.append(&mut self.entries);
                shuffle(&mut rest, seed);
                debug_assert_eq!(head[0], current);
                head.append(&mut rest);
                self.entries = head;
            }
            self.position = 0;
        } else if let Some(natural) = self.natural.take() {
            let queued: Vec<Entry> = self
                .entries
                .iter()
                .skip(self.position + 1)
                .take(self.queued)
                .copied()
                .collect();
            let mut ordered = Vec::with_capacity(self.entries.len());
            for uid in natural {
                if queued.iter().all(|entry| entry.uid != uid) {
                    ordered.extend(self.entries.iter().find(|entry| entry.uid == uid).copied());
                }
            }
            self.entries = ordered;
            self.position = current.and_then(|entry| self.find(entry.uid)).unwrap_or(0);
            let behind = (self.position + 1).min(self.entries.len());
            self.entries.splice(behind..behind, queued);
        }
        self.revision += 1;
    }

    /// `position repeat queued custom;tracks;natural order as indices;source` — enough to
    /// rebuild the queue. The first app version wrote the first two numbers and no source.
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
        let kind = match self.source.kind {
            QueueSource::Unknown => "u".to_string(),
            QueueSource::AllTracks => "a".to_string(),
            QueueSource::Playlist(id) => format!("p{id}"),
        };
        format!(
            "{} {} {} {};{tracks};{natural};{kind} {}",
            self.position,
            repeat_code(self.repeat),
            self.queued,
            u8::from(self.custom),
            self.source.name.replace(['\n', '\r'], " "),
        )
    }

    pub fn restore(saved: &str) -> Option<Self> {
        fn numbers<T: std::str::FromStr>(list: &str) -> Option<Vec<T>> {
            list.split(',')
                .filter(|value| !value.is_empty())
                .map(|value| value.parse().ok())
                .collect()
        }
        let mut parts = saved.splitn(4, ';');
        let mut state = parts.next()?.split(' ');
        let position: usize = state.next()?.parse().ok()?;
        let repeat: i32 = state.next()?.parse().ok()?;
        let queued: usize = state.next().and_then(|n| n.parse().ok()).unwrap_or(0);
        let custom = state.next() == Some("1");
        let tracks: Vec<i64> = numbers(parts.next()?)?;
        let order: Vec<usize> = numbers(parts.next()?)?;
        let (kind, name) = parts
            .next()
            .and_then(|source| source.split_once(' '))
            .unwrap_or_default();
        let kind = match kind.split_at_checked(1) {
            Some(("p", id)) => id
                .parse()
                .map_or(QueueSource::Unknown, QueueSource::Playlist),
            Some(("a", _)) => QueueSource::AllTracks,
            _ => QueueSource::Unknown,
        };
        let mut queue = Queue::default();
        let name = name.to_string();
        queue.replace(&tracks, position, false, Source { kind, name });
        queue.repeat = repeat_from_code(repeat);
        queue.queued = queued.min(tracks.len().saturating_sub(queue.position + 1));
        queue.custom = custom;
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
        queue.replace(tracks, start, false, Source::default());
        queue
    }

    fn tracks(queue: &Queue) -> Vec<i64> {
        queue.entries().iter().map(|entry| entry.track).collect()
    }

    #[rstest]
    #[case::off_middle(RepeatMode::Off, 1, Some(30))]
    #[case::off_end(RepeatMode::Off, 2, None)]
    #[case::all_end(RepeatMode::All, 2, Some(10))]
    #[case::one(RepeatMode::One, 1, Some(20))]
    fn what_follows_a_finished_track(
        #[case] repeat: RepeatMode,
        #[case] at: usize,
        #[case] expected: Option<i64>,
    ) {
        let mut queue = queue(&[10, 20, 30], at);
        queue.set_repeat(repeat);
        let uid = queue.current().unwrap().uid;
        assert_eq!(queue.after(uid).map(|entry| entry.track), expected);
    }

    #[test]
    fn a_radio_replaces_all_but_the_current_track() {
        let mut queue = queue(&[1, 2, 3], 1);
        queue.enqueue(&[9], false, false);
        let playing = queue.current().unwrap();
        queue.follow_with(&[20, 21, 22], 7);
        assert_eq!(tracks(&queue), [2, 20, 21, 22]);
        assert_eq!(queue.current(), Some(playing));
        assert!(!queue.is_custom() && queue.queued() == 0);

        queue.set_shuffle(true, 3);
        queue.follow_with(&[30, 31], 7);
        assert!(queue.is_shuffled());
        assert_eq!(queue.current(), Some(playing));
        queue.set_shuffle(false, 0);
        assert_eq!(tracks(&queue), [2, 30, 31]);
    }

    #[test]
    fn mixed_tracks_follow_their_anchors_and_are_replaced_by_the_next_mix() {
        let mut queue = queue(&[1, 2, 3, 4], 1);
        queue.enqueue(&[9], false, false);
        let plan = queue.mix_plan();
        assert_eq!(plan.basis, [1, 2, 9, 3, 4]);
        // Behind what was queued by hand, and behind the two after it.
        assert_eq!(plan.anchors, 3);
        assert!(queue.mix_in(&plan, &[100, 101, 102, 103], &[1, 2, 1]));
        assert_eq!(tracks(&queue), [1, 2, 9, 100, 3, 101, 102, 4, 103]);
        assert!(!queue.mix_in(&plan, &[200], &[1]), "the queue is another");

        queue.select(3);
        let plan = queue.mix_plan();
        assert_eq!(plan.basis, [1, 2, 9, 3, 4]);
        assert_eq!(plan.keep, [1, 2, 9, 100, 3, 4]);
        assert!(queue.mix_in(&plan, &[200, 201], &[1, 1, 1]));
        assert_eq!(tracks(&queue), [1, 2, 9, 100, 200, 3, 201, 4]);
    }

    #[test]
    fn a_mix_survives_turning_shuffle_off() {
        let mut queue = queue(&[1, 2, 3], 0);
        queue.set_shuffle(true, 11);
        let plan = queue.mix_plan();
        assert!(queue.mix_in(&plan, &[100, 101, 102], &[1, 1, 1]));
        let shuffled = tracks(&queue);
        queue.set_shuffle(false, 0);
        let plain = tracks(&queue);
        for mixed in [100, 101, 102] {
            let before = |list: &[i64]| list[list.iter().position(|&t| t == mixed).unwrap() - 1];
            assert_eq!(before(&shuffled), before(&plain));
        }
    }

    #[test]
    fn a_queue_goes_on_from_what_was_played() {
        let mut queue = queue(&[1, 2, 3, 4], 0);
        queue.select(3);
        queue.select(1);
        queue.select(3);
        assert_eq!(queue.played_tail(5), [1, 2, 4]);
        assert_eq!(queue.played_tail(2), [2, 4]);
        assert!(queue.go_on_with(&[50, 51]));
        assert_eq!(queue.current().unwrap().track, 50);
        assert_eq!(tracks(&queue), [1, 2, 3, 4, 50, 51]);
        assert!(!queue.go_on_with(&[]));
    }

    #[test]
    fn asking_for_the_next_track_leaves_repeat_one() {
        let mut queue = queue(&[10, 20], 0);
        queue.set_repeat(RepeatMode::One);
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
        queue.enqueue(&[99], false, false);
        assert_eq!(tracks(&queue)[..2], [2, 99]);
        queue.enqueue(&[100], false, false);
        queue.set_shuffle(false, 0);
        assert_eq!(tracks(&queue), [1, 2, 99, 100, 3, 4]);
        assert_eq!(queue.queued(), 2);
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
        queue.set_repeat(RepeatMode::All);
        queue.set_shuffle(true, 7);
        queue.skip_next();
        let mut restored = Queue::restore(&queue.save()).unwrap();
        assert_eq!(tracks(&restored), tracks(&queue));
        assert_eq!(restored.position(), 1);
        assert_eq!(restored.repeat(), RepeatMode::All);
        restored.set_shuffle(false, 0);
        assert_eq!(tracks(&restored), [10, 20, 30, 40, 50]);
    }

    #[test]
    fn what_was_queued_by_hand_plays_first_and_in_order() {
        let mut queue = queue(&[10, 20, 30], 0);
        assert_eq!(queue.enqueue(&[1, 2], false, false), 2);
        queue.enqueue(&[3], false, false);
        queue.enqueue(&[4], true, false);
        assert_eq!(tracks(&queue), [10, 4, 1, 2, 3, 20, 30]);
        assert_eq!(queue.queued(), 4);
        assert!(queue.is_custom());
        queue.skip_next();
        assert_eq!(queue.queued(), 3);
        queue.select(3);
        assert_eq!(queue.queued(), 1);
        queue.select(0);
        assert_eq!(queue.queued(), 0);
    }

    #[test]
    fn a_track_already_queued_can_be_left_out() {
        let mut queue = queue(&[10, 20], 0);
        assert_eq!(queue.enqueue(&[20, 5, 5], false, true), 1);
        assert_eq!(tracks(&queue), [10, 5, 20]);
        assert_eq!(queue.enqueue(&[5], false, true), 0);
    }

    #[rstest]
    #[case::out_of_the_block(1, 4, 1)]
    #[case::into_the_block(4, 2, 3)]
    #[case::within(1, 2, 2)]
    #[case::elsewhere(4, 5, 2)]
    #[case::the_current_one_past_it(0, 3, 0)]
    fn dragging_keeps_count_of_the_block(
        #[case] from: usize,
        #[case] to: usize,
        #[case] queued: usize,
    ) {
        let mut queue = queue(&[10, 20, 30, 40], 0);
        queue.enqueue(&[1, 2], false, false);
        queue.move_entry(from, to);
        assert_eq!(queue.queued(), queued);
    }

    #[test]
    fn shuffle_leaves_the_hand_queued_block_alone() {
        let all: Vec<i64> = (0..20).collect();
        let mut queue = queue(&all, 4);
        queue.enqueue(&[100, 101], false, false);
        queue.set_shuffle(true, 3);
        assert_eq!(tracks(&queue)[..3], [4, 100, 101]);
        assert_eq!(queue.queued(), 2);
        queue.set_shuffle(false, 0);
        assert_eq!(tracks(&queue)[4..8], [4, 100, 101, 5]);
    }

    #[test]
    fn a_playlist_that_changed_keeps_what_plays() {
        let mut queue = queue(&[10, 20, 30], 1);
        queue.enqueue(&[7], false, false);
        let uid = queue.current().unwrap().uid;
        queue.refresh(&[5, 20, 40], 1);
        assert_eq!(tracks(&queue), [5, 20, 7, 40]);
        assert_eq!(queue.current().unwrap().uid, uid);
        queue.refresh(&[1, 2], 1);
        assert_eq!(tracks(&queue), [5, 20, 7, 40]);
    }

    #[test]
    fn a_session_of_the_first_version_still_opens() {
        let queue = Queue::restore("1 2;10,20,30;2,0,1").unwrap();
        assert_eq!(tracks(&queue), [10, 20, 30]);
        assert_eq!(queue.position(), 1);
        assert_eq!(queue.repeat(), RepeatMode::One);
        assert!(queue.is_shuffled());
        assert_eq!(*queue.source(), Source::default());
    }

    #[test]
    fn the_source_and_the_block_survive_a_restart() {
        let mut queue = Queue::default();
        let source = Source {
            kind: QueueSource::Playlist(12),
            name: "Slow; late\nnight".into(),
        };
        queue.replace(&[1, 2, 3], 0, false, source);
        queue.enqueue(&[9], false, false);
        let restored = Queue::restore(&queue.save()).unwrap();
        assert_eq!(restored.queued(), 1);
        assert!(restored.is_custom());
        assert_eq!(restored.source().kind, QueueSource::Playlist(12));
        assert_eq!(restored.source().name, "Slow; late night");
    }

    #[rstest]
    #[case("")]
    #[case("x")]
    #[case("0 0;1,b;")]
    fn a_damaged_session_is_ignored(#[case] saved: &str) {
        assert!(Queue::restore(saved).is_none());
    }
}
