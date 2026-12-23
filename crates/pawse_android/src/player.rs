//! Playback: pulls decoded audio for the output, across track boundaries without a gap,
//! and answers what is audible right now.
//!
//! The platform side owns the clock. Its playback thread calls [`Player::start`] after a
//! jump, then [`Player::render`] whenever the output buffer has room, and passes the
//! output's playback head to everything that asks about "now". Nothing here runs by
//! itself, so a paused player costs nothing.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use audio_common::AudioSamples;
use equalizer::{Control, Processor};
use loudness::{GainStage, Switch};
use spectrum::Analyzer;

use crate::queue::{Entry, Queue, Repeat, random_seed};
use crate::stream::{SourceFormat, Stream, TrackFile};
use crate::timeline::{Mark, Timeline};

pub type Resolve = Box<dyn Fn(i64) -> Option<TrackFile> + Send + Sync>;

/// Going "back" this far into a track restarts it instead.
const RESTART_AFTER_MS: u64 = 3_000;
const TAP_SECONDS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rendered {
    /// This many frames were written; possibly fewer than asked for.
    Frames(usize),
    /// The next track needs another sample rate: play out what is buffered, rebuild the
    /// output at the rate [`Player::switch`] returns, and go on.
    Switch,
    /// The queue is over.
    End,
}

struct Playing {
    uid: u32,
    stream: Stream,
}

struct Engine {
    playing: Option<Playing>,
    /// Opened, but waiting for the output to be rebuilt.
    staged: Option<Playing>,
    /// The slot decoded last, kept once its stream is gone to find its successor.
    last_uid: Option<u32>,
    pending: AudioSamples,
    offset: usize,
    written: u64,
    rate: u32,
    gain: GainStage,
    equalizer: Processor,
}

/// The last few seconds sent to the output, for the spectrum.
#[derive(Default)]
struct Tap {
    ring: Vec<f32>,
    end: u64,
    rate: u32,
}

impl Tap {
    fn reset(&mut self, rate: u32) {
        self.ring.clear();
        self.end = 0;
        self.rate = rate;
    }

    /// `end` is the output's frame count after `stereo`: a tap may join at any time.
    fn push(&mut self, stereo: &[f32], end: u64) {
        let size = self.rate as usize * TAP_SECONDS;
        if size == 0 {
            return;
        }
        self.ring.resize(size, 0.0);
        self.end = end - stereo.len() as u64 / 2;
        for frame in stereo.as_chunks::<2>().0 {
            self.ring[(self.end % size as u64) as usize] = (frame[0] + frame[1]) * 0.5;
            self.end += 1;
        }
    }

    /// Copy the stretch ending at `head`, padding with silence what is not held.
    fn read(&self, head: u64, out: &mut [f32]) {
        let size = self.ring.len() as u64;
        let first = head as i64 - out.len() as i64;
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = u64::try_from(first + i as i64)
                .ok()
                .filter(|&at| at < self.end && at + size >= self.end)
                .map_or(0.0, |at| self.ring[(at % size) as usize]);
        }
    }
}

pub struct Now {
    pub entry: Entry,
    pub index: usize,
    pub len: usize,
    pub position_ms: u64,
    pub format: SourceFormat,
}

pub struct Player {
    resolve: Resolve,
    queue: Mutex<Queue>,
    timeline: Mutex<Timeline>,
    engine: Mutex<Engine>,
    tap: Mutex<Tap>,
    tapping: AtomicBool,
    analyzer: Mutex<Analyzer>,
    equalizer: Arc<Control>,
    normalize: Arc<Switch>,
    /// Where to start when nothing is loaded: a restored session, or a seek while idle.
    resume_ms: Mutex<u64>,
    error: Mutex<Option<String>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Player {
    pub fn new(resolve: Resolve) -> Self {
        let equalizer = Arc::new(Control::new(None));
        let normalize = Arc::new(Switch::new(false));
        Self {
            resolve,
            queue: Mutex::default(),
            timeline: Mutex::default(),
            engine: Mutex::new(Engine {
                playing: None,
                staged: None,
                last_uid: None,
                pending: AudioSamples::F32(Vec::new()),
                offset: 0,
                written: 0,
                rate: 0,
                gain: GainStage::new(Arc::clone(&normalize)),
                equalizer: Processor::new(Arc::clone(&equalizer)),
            }),
            tap: Mutex::default(),
            tapping: AtomicBool::new(false),
            analyzer: Mutex::default(),
            equalizer,
            normalize,
            resume_ms: Mutex::new(0),
            error: Mutex::default(),
        }
    }

    pub fn queue(&self) -> MutexGuard<'_, Queue> {
        lock(&self.queue)
    }

    pub fn equalizer(&self) -> &Control {
        &self.equalizer
    }

    pub fn normalize(&self, on: bool) {
        self.normalize.set(on);
    }

    pub fn take_error(&self) -> Option<String> {
        lock(&self.error).take()
    }

    fn open(&self, entry: Entry, at_ms: u64) -> Option<Playing> {
        let opened = (self.resolve)(entry.track)
            .ok_or_else(|| "this track is no longer in the library".to_string())
            .and_then(|file| Stream::open(&file, at_ms));
        match opened {
            Ok(stream) => Some(Playing {
                uid: entry.uid,
                stream,
            }),
            Err(error) => {
                log::warn!("cannot play: {error}");
                *lock(&self.error) = Some(error);
                None
            }
        }
    }

    /// Open the queue's current track `at_ms` into it, skipping over tracks that cannot
    /// be played, and return the rate the output has to run at. `None` if nothing plays.
    /// The output must have dropped whatever it had buffered.
    pub fn start(&self, at_ms: u64) -> Option<u32> {
        let mut engine = lock(&self.engine);
        engine.playing = None;
        engine.staged = None;
        engine.last_uid = None;
        lock(&self.timeline).reset(0);
        *lock(&self.resume_ms) = 0;
        let mut at_ms = at_ms;
        // Not inlined: a guard in the loop header would stay locked for the whole loop.
        let tries = self.queue().entries().len();
        for _ in 0..tries {
            let entry = self.queue().current()?;
            if let Some(playing) = self.open(entry, at_ms) {
                let rate = playing.stream.rate();
                self.reset_output(&mut engine, rate);
                self.begin(&mut engine, playing, at_ms, false);
                return Some(rate);
            }
            at_ms = 0;
            if !self.queue().skip_next() {
                break;
            }
        }
        None
    }

    /// Continue with the track [`Rendered::Switch`] announced, on a fresh output.
    pub fn switch(&self) -> Option<u32> {
        let mut engine = lock(&self.engine);
        let staged = engine.staged.take()?;
        {
            let mut queue = self.queue();
            let index = queue.find(staged.uid)?;
            queue.select(index);
        }
        let rate = staged.stream.rate();
        self.reset_output(&mut engine, rate);
        self.begin(&mut engine, staged, 0, false);
        Some(rate)
    }

    fn reset_output(&self, engine: &mut Engine, rate: u32) {
        engine.rate = rate;
        engine.written = 0;
        engine.offset = 0;
        engine.pending = AudioSamples::F32(Vec::new());
        lock(&self.timeline).reset(rate);
        lock(&self.tap).reset(rate);
    }

    fn begin(&self, engine: &mut Engine, playing: Playing, at_ms: u64, continuous: bool) {
        engine
            .gain
            .set_track(loudness::factor(playing.stream.replay_gain()), continuous);
        lock(&self.timeline).push(Mark {
            frame: engine.written,
            uid: playing.uid,
            start_ms: at_ms,
            format: playing.stream.format(),
        });
        engine.last_uid = Some(playing.uid);
        engine.playing = Some(playing);
    }

    /// Fill `out` with interleaved stereo.
    pub fn render(&self, out: &mut [f32]) -> Rendered {
        let mut engine = lock(&self.engine);
        let engine = &mut *engine;
        let mut filled = 0;
        while filled < out.len() {
            let pending = engine.pending.f32_mut();
            if engine.offset < pending.len() {
                let count = (pending.len() - engine.offset).min(out.len() - filled);
                out[filled..filled + count]
                    .copy_from_slice(&pending[engine.offset..engine.offset + count]);
                engine.offset += count;
                filled += count;
                engine.written += count as u64 / 2;
                continue;
            }
            engine.offset = 0;
            if self.decode(engine) {
                continue;
            }
            let ended = match self.follow(engine) {
                Some(ended) => ended,
                None => continue,
            };
            if filled == 0 {
                return ended;
            }
            break;
        }
        if self.tapping.load(Ordering::Relaxed) {
            lock(&self.tap).push(&out[..filled], engine.written);
        }
        Rendered::Frames(filled / 2)
    }

    /// Decode and process the next block into `pending`. `false` when the track is over.
    fn decode(&self, engine: &mut Engine) -> bool {
        let AudioSamples::F32(block) = &mut engine.pending else {
            return false;
        };
        let Some(playing) = &mut engine.playing else {
            block.clear();
            return false;
        };
        let more = playing.stream.next(block).unwrap_or_else(|error| {
            log::warn!("playback stopped early: {error}");
            *lock(&self.error) = Some(error);
            block.clear();
            false
        });
        if !more {
            engine.playing = None;
            return false;
        }
        engine.gain.process(&mut engine.pending, 2);
        if engine.equalizer.prepare(engine.rate, 2) {
            engine.equalizer.process(engine.pending.f32_mut());
        }
        true
    }

    /// Move on to the next track. `None` if it plays on in the same output.
    fn follow(&self, engine: &mut Engine) -> Option<Rendered> {
        if engine.staged.is_some() {
            return Some(Rendered::Switch);
        }
        let tries = self.queue().entries().len();
        for _ in 0..tries {
            let next = {
                let queue = self.queue();
                engine.last_uid.and_then(|uid| queue.after(uid))
            };
            let Some(next) = next else { break };
            match self.open(next, 0) {
                Some(playing) if playing.stream.rate() == engine.rate => {
                    self.begin(engine, playing, 0, true);
                    return None;
                }
                Some(playing) => {
                    engine.last_uid = Some(playing.uid);
                    engine.staged = Some(playing);
                    return Some(Rendered::Switch);
                }
                None => engine.last_uid = Some(next.uid),
            }
        }
        Some(Rendered::End)
    }

    /// Bring the queue up to the audible track. `true` if that changed it.
    pub fn advance(&self, head: u64) -> bool {
        let Some(mark) = lock(&self.timeline).advance(head) else {
            return false;
        };
        let mut queue = self.queue();
        match queue.find(mark.uid) {
            Some(index) => queue.select(index),
            None => false,
        }
    }

    /// Whether what was decoded ahead no longer matches the queue, after an edit to it.
    pub fn is_stale(&self) -> bool {
        let engine = lock(&self.engine);
        let queue = self.queue();
        let mut chain = lock(&self.timeline).uids();
        let Some(&first) = chain.first() else {
            return false;
        };
        if queue.current().map(|entry| entry.uid) != Some(first) {
            return true;
        }
        chain.extend(engine.staged.as_ref().map(|staged| staged.uid));
        let follows = |pair: &[u32]| queue.after(pair[0]).map(|e| e.uid) == Some(pair[1]);
        let over = engine.playing.is_none() && engine.staged.is_none();
        !chain.windows(2).all(follows)
            || (over
                && chain
                    .last()
                    .is_some_and(|&last| queue.after(last).is_some()))
    }

    pub fn now(&self, head: u64) -> Option<Now> {
        let (position_ms, format) = {
            let timeline = lock(&self.timeline);
            (
                timeline.position_ms(head),
                timeline.format(head).unwrap_or_default(),
            )
        };
        let queue = self.queue();
        Some(Now {
            entry: queue.current()?,
            index: queue.position(),
            len: queue.entries().len(),
            position_ms: position_ms.unwrap_or_else(|| *lock(&self.resume_ms)),
            format,
        })
    }

    pub fn until_change_ms(&self, head: u64) -> Option<u64> {
        lock(&self.timeline).until_change_ms(head)
    }

    /// Forget the decoder and its buffers; the position is kept for the next start.
    pub fn unload(&self, resume_ms: u64) {
        let mut engine = lock(&self.engine);
        engine.playing = None;
        engine.staged = None;
        engine.last_uid = None;
        engine.pending = AudioSamples::F32(Vec::new());
        engine.offset = 0;
        lock(&self.timeline).reset(0);
        lock(&self.tap).ring = Vec::new();
        *lock(&self.resume_ms) = resume_ms;
    }

    pub fn skip_previous(&self, position_ms: u64) {
        if position_ms < RESTART_AFTER_MS {
            self.queue().skip_previous();
        }
    }

    pub fn set_modes(&self, shuffle: bool, repeat: Repeat) {
        let mut queue = self.queue();
        queue.set_repeat(repeat);
        queue.set_shuffle(shuffle, random_seed());
    }

    /// Only a visible spectrum pays for keeping the samples around.
    pub fn set_tapping(&self, on: bool) {
        self.tapping.store(on, Ordering::Relaxed);
        if !on {
            lock(&self.tap).ring = Vec::new();
            lock(&self.analyzer).reset();
        }
    }

    /// Write levels, then peaks, in dB for `out.len() / 2` points. `head` is `None` while
    /// paused, which lets the curve fall. Returns `false` once there is nothing to draw.
    pub fn spectrum(&self, head: Option<u64>, seconds: f32, out: &mut [f32]) -> bool {
        let points = out.len() / 2;
        let mut analyzer = lock(&self.analyzer);
        analyzer.set_points(points);
        let rate = head.and_then(|head| {
            let tap = lock(&self.tap);
            (tap.rate > 0 && !tap.ring.is_empty()).then(|| {
                tap.read(head, analyzer.signal_tail_mut(tap.rate));
                tap.rate
            })
        });
        analyzer.update_with(rate, seconds, false, true);
        out[..points].copy_from_slice(analyzer.levels());
        out[points..points * 2].copy_from_slice(analyzer.peaks());
        rate.is_some() || !analyzer.is_settled(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream::tests::{scratch_dir, write_ramp, write_wav};
    use std::collections::HashMap;
    use std::path::PathBuf;

    const RATE: u32 = 48_000;

    fn player(files: &[(i64, PathBuf)], start: usize) -> Player {
        let files: HashMap<i64, PathBuf> = files.iter().cloned().collect();
        let player = Player::new(Box::new(move |id| {
            files.get(&id).map(|path| TrackFile {
                path: path.clone(),
                start_ms: 0,
                duration_ms: None,
            })
        }));
        player.queue().replace(&[1, 2, 3], start, false);
        player
    }

    fn ramps(name: &str, rates: [u32; 3]) -> Vec<(i64, PathBuf)> {
        let dir = scratch_dir(name);
        (0..3)
            .map(|i| {
                let path = dir.join(format!("{i}.wav"));
                write_ramp(&path, rates[i], i as i16 * 5_000, 5_000);
                (i as i64 + 1, path)
            })
            .collect()
    }

    fn drain(player: &Player) -> (Vec<i32>, Rendered) {
        let (mut all, mut buffer) = (Vec::new(), vec![0.0; 1_400]);
        loop {
            match player.render(&mut buffer) {
                Rendered::Frames(frames) => all.extend(
                    buffer[..frames * 2]
                        .iter()
                        .step_by(2)
                        .map(|s| (s * 32768.0) as i32),
                ),
                other => return (all, other),
            }
        }
    }

    #[test]
    fn an_album_plays_without_losing_or_adding_a_frame() {
        let player = player(&ramps("gapless", [RATE; 3]), 0);
        assert_eq!(player.start(0), Some(RATE));
        let (heard, end) = drain(&player);
        assert_eq!(end, Rendered::End);
        assert_eq!(heard, (0..15_000).collect::<Vec<i32>>());
    }

    #[test]
    fn the_queue_follows_the_ear_not_the_decoder() {
        let player = player(&ramps("ear", [RATE; 3]), 0);
        player.start(0);
        drain(&player);
        assert_eq!(player.now(0).unwrap().index, 0);
        assert!(!player.advance(4_999));
        assert!(player.advance(5_000));
        assert_eq!(player.now(5_048).unwrap().index, 1);
        assert_eq!(player.now(5_048).unwrap().position_ms, 1);
        assert_eq!(player.until_change_ms(9_952), Some(1));
    }

    #[test]
    fn another_rate_waits_for_a_new_output() {
        let player = player(&ramps("switch", [RATE, 44_100, 44_100]), 0);
        player.start(0);
        let (heard, end) = drain(&player);
        assert_eq!((heard.len(), end), (5_000, Rendered::Switch));
        assert_eq!(player.switch(), Some(44_100));
        assert_eq!(player.now(0).unwrap().index, 1);
        let (heard, end) = drain(&player);
        assert_eq!((heard.len(), end), (10_000, Rendered::End));
    }

    #[test]
    fn a_missing_file_is_stepped_over_and_reported() {
        let mut files = ramps("missing", [RATE; 3]);
        files[1].1 = PathBuf::from("/nowhere.wav");
        let player = player(&files, 0);
        player.start(0);
        let (heard, _) = drain(&player);
        assert_eq!(heard.len(), 10_000);
        assert!(player.take_error().unwrap().contains("/nowhere.wav"));
        player.queue().select(1);
        player.start(0);
        assert_eq!(player.now(0).unwrap().index, 2);
    }

    #[test]
    fn a_queue_where_nothing_plays_gives_up() {
        let player = player(&[], 0);
        player.queue().set_repeat(Repeat::All);
        assert_eq!(player.start(0), None);
        assert_eq!(player.render(&mut [0.0; 64]), Rendered::End);
    }

    #[test]
    fn an_edit_behind_the_decoder_is_noticed() {
        let player = player(&ramps("stale", [RATE; 3]), 0);
        player.start(0);
        player.render(&mut [0.0; 1_000]);
        assert!(!player.is_stale());
        player.queue().append(&[1]);
        assert!(
            !player.is_stale(),
            "nothing past the current track is out yet"
        );
        for _ in 0..12 {
            player.render(&mut [0.0; 1_000]);
        }
        assert!(!player.is_stale());
        player.queue().play_next(&[3]);
        assert!(player.is_stale());
    }

    #[test]
    fn appending_after_the_end_was_decoded_is_noticed() {
        let player = player(&ramps("append", [RATE; 3]), 2);
        player.start(0);
        drain(&player);
        assert!(!player.is_stale());
        player.queue().append(&[1]);
        assert!(player.is_stale());
    }

    #[test]
    fn the_spectrum_hears_what_the_head_is_at_and_then_falls_silent() {
        let path = scratch_dir("spectrum").join("tone.wav");
        write_wav(&path, RATE, 15_000, |i| {
            ((i as f32 * 0.13).sin() * 16_000.0) as i16
        });
        let player = player(&[(1, path)], 0);
        player.start(0);
        // The view may well open in the middle of a track.
        player.render(&mut [0.0; 9_000]);
        player.set_tapping(true);
        drain(&player);
        let mut out = [0.0; 256];
        assert!(player.spectrum(Some(12_000), 0.1, &mut out));
        assert!(out[..128].iter().any(|&level| level > -60.0));
        let mut frames = 0;
        while player.spectrum(None, 0.25, &mut out) {
            frames += 1;
            assert!(frames < 100, "the curve has to settle");
        }
    }

    #[test]
    fn unloading_keeps_the_place() {
        let player = player(&ramps("unload", [RATE; 3]), 1);
        player.start(0);
        player.unload(40);
        assert_eq!(player.now(0).unwrap().position_ms, 40);
    }
}
