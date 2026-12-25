//! Playback: pulls decoded audio for the output, across track boundaries without a gap,
//! and answers what is audible right now.
//!
//! The platform side owns the clock. Its playback thread calls [`Player::start`] after a
//! jump, then [`Player::render`] whenever the output buffer has room, and passes the
//! output's playback head to everything that asks about "now". Nothing here runs by
//! itself, so a paused player costs nothing.
//!
//! A track from a server may not be there yet. Then [`Player::start`] and
//! [`Player::render`] say so, `wake` is called once it is, and [`Player::arrive`] or the
//! next [`Player::render`] goes on.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use app_core::queue::RepeatMode;
use app_core::settings::CrossfadeSettings;
use audio_common::crossfade::{MIN_FADE, Ramp, fade_length};
use audio_common::{AudioSamples, ReplayGain};
use equalizer::{Control, Processor};
use loudness::{GainStage, Switch};
use spectrum::Analyzer;

use crate::queue::{Entry, Queue, random_seed};
use crate::relay::{Failure, Poll, Relay, RemoteTrack};
use crate::resample::Resampler;
use crate::stream::{Next, SourceFormat, Stream, TrackFile};
use crate::timeline::{Mark, Timeline};

/// Where a track is to be had.
pub enum Source {
    File(TrackFile),
    Remote(RemoteTrack),
}

/// What the player has to know about the tracks it is given by id.
pub trait Tracks: Send + Sync {
    fn source(&self, track: i64) -> Option<Source>;

    fn length_ms(&self, track: i64) -> u64;

    /// Whether `next` carries on an album right after `current`, so that the two belong
    /// together without a crossfade.
    fn continues(&self, _current: i64, _next: i64) -> bool {
        false
    }

    /// The gain of a track whose tags name none, from a measurement kept or made now.
    fn measured_gain(&self, _track: i64, _file: &TrackFile) -> Option<ReplayGain> {
        None
    }

    /// Called every few seconds of music: time to fetch `next` if `current` is all there.
    fn look_ahead(&self, _current: i64, _next: i64) {}
}

/// Going "back" this far into a track restarts it instead.
const RESTART_AFTER_MS: u64 = 3_000;
const TAP_SECONDS: usize = 3;
/// How much of a track may be left when one from a server is opened to follow it.
const OPEN_EARLY: Duration = Duration::from_secs(20);
const LOOK_AHEAD_EVERY_SECONDS: u64 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rendered {
    /// This many frames were written; possibly fewer than asked for.
    Frames(usize),
    /// The next track needs another sample rate: play out what is buffered, rebuild the
    /// output at the rate [`Player::switch`] returns, and go on.
    Switch,
    /// The queue is over.
    End,
    /// Nothing is there yet; `wake` tells when to go on.
    Waiting,
    /// The server stayed away. Play out what is buffered and call [`Player::give_up`].
    Broken,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Started {
    /// Run the output at this rate.
    Rate(u32),
    /// `wake` tells when to ask [`Player::arrive`].
    Waiting,
    /// The server cannot be reached.
    Broken,
    Nothing,
}

/// A track being decoded, at the rate the output wants.
struct Audio {
    origin: Origin,
    resampler: Option<Box<Resampler>>,
    over: bool,
}

enum Origin {
    Local(Box<Stream>),
    Remote(Relay),
}

impl Audio {
    /// `wanted` is the only rate the output takes, or 0 if it takes the track's own.
    fn new(origin: Origin, rate: u32, wanted: u32) -> Self {
        let resampler = (wanted != 0)
            .then(|| Resampler::new(rate, wanted))
            .flatten();
        Self {
            origin,
            resampler: resampler.map(Box::new),
            over: false,
        }
    }

    fn relay(&self) -> Option<&Relay> {
        match &self.origin {
            Origin::Remote(relay) => Some(relay),
            Origin::Local(_) => None,
        }
    }

    fn into_relay(self) -> Option<Relay> {
        match self.origin {
            Origin::Remote(relay) => Some(relay),
            Origin::Local(_) => None,
        }
    }

    fn next(&mut self, out: &mut Vec<f32>) -> Next {
        if self.over {
            return Next::End;
        }
        let next = self.origin.next(out);
        let Some(resampler) = &mut self.resampler else {
            return next;
        };
        match next {
            Next::Block => resampler.process(out),
            Next::End => {
                self.over = true;
                resampler.finish(out);
                if !out.is_empty() {
                    return Next::Block;
                }
            }
            Next::Wait | Next::Broken(_) => {}
        }
        next
    }

    fn remaining(&self) -> Option<u64> {
        let left = self.origin.remaining()?;
        let resampler = self.resampler.as_ref();
        Some(resampler.map_or(left, |resampler| resampler.scaled(left)))
    }
}

impl Origin {
    fn next(&mut self, out: &mut Vec<f32>) -> Next {
        match self {
            Self::Remote(relay) => relay.next(out),
            Self::Local(stream) => match stream.next(out) {
                Ok(true) => Next::Block,
                Ok(false) => Next::End,
                Err(message) => Next::Broken(Failure {
                    message,
                    network: false,
                }),
            },
        }
    }

    fn remaining(&self) -> Option<u64> {
        match self {
            Self::Local(stream) => stream.remaining(),
            Self::Remote(relay) => relay.remaining(),
        }
    }
}

struct Playing {
    uid: u32,
    track: i64,
    audio: Audio,
    rate: u32,
    format: SourceFormat,
    gain: Option<ReplayGain>,
}

/// A track on its way from a server.
struct Coming {
    uid: u32,
    track: i64,
    relay: Relay,
}

enum Opened {
    Ready(Box<Playing>),
    Coming(Coming),
    Failed(Failure),
}

/// The current track, while it is not there yet.
struct Arriving {
    coming: Coming,
    at_ms: u64,
}

/// The track fading out under the one that follows it.
struct Outgoing {
    audio: Audio,
    gain: GainStage,
    block: Vec<f32>,
    pending: Vec<f32>,
    over: bool,
    ramp: Ramp,
}

impl Outgoing {
    fn mix_under(&mut self, incoming: &mut [f32]) {
        while !self.over && self.pending.len() < incoming.len() {
            if self.audio.next(&mut self.block) != Next::Block {
                self.over = true;
                break;
            }
            let mut samples = AudioSamples::F32(std::mem::take(&mut self.block));
            self.gain.process(&mut samples, 2);
            self.pending.extend_from_slice(samples.f32_mut());
            if let AudioSamples::F32(block) = samples {
                self.block = block;
            }
        }
        let used = self.ramp.mix(incoming, &self.pending, 2);
        self.pending.drain(..used);
    }
}

enum Decoded {
    Block,
    Over,
    Wait,
    Broken,
}

struct Engine {
    playing: Option<Playing>,
    /// Opened, but waiting for the output to be rebuilt.
    staged: Option<Playing>,
    arriving: Option<Arriving>,
    /// Opened ahead to follow the current track.
    upcoming: Option<Coming>,
    /// The slot whose server stayed away when its turn had come.
    lost: Option<u32>,
    /// Tracks that may still be stepped over before giving up on the queue.
    tries: usize,
    /// The frame at which to think of the next track again.
    look_at: u64,
    outgoing: Option<Outgoing>,
    /// The slot that was looked at for a crossfade and gets none.
    unmixed: Option<u32>,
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

/// What is done to the sound on its way out.
#[derive(Debug, Clone)]
pub struct Signal {
    pub format: SourceFormat,
    /// What leaves here.
    pub rate: u32,
    pub equalized: bool,
    pub normalized: bool,
    pub crossfades: bool,
}

pub struct Player {
    tracks: Arc<dyn Tracks>,
    queue: Mutex<Queue>,
    timeline: Mutex<Timeline>,
    engine: Mutex<Engine>,
    tap: Mutex<Tap>,
    tapping: AtomicBool,
    equalizer: Arc<Control>,
    normalize: Arc<Switch>,
    crossfade: Mutex<CrossfadeSettings>,
    /// Stop when the current track is over, once, for the sleep timer.
    last_track: AtomicBool,
    /// Where to start when nothing is loaded: a restored session, or a seek while idle.
    resume_ms: Mutex<u64>,
    error: Mutex<Option<String>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// The only rate the output takes, or 0.
    wanted_rate: AtomicU32,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Player {
    /// `wake` is called from another thread when a track that was waited for is there.
    pub fn new(tracks: Arc<dyn Tracks>, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let equalizer = Arc::new(Control::new(None));
        let normalize = Arc::new(Switch::new(false));
        Self {
            tracks,
            queue: Mutex::default(),
            timeline: Mutex::default(),
            engine: Mutex::new(Engine {
                playing: None,
                staged: None,
                arriving: None,
                upcoming: None,
                lost: None,
                tries: 0,
                look_at: 0,
                outgoing: None,
                unmixed: None,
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
            equalizer,
            normalize,
            crossfade: Mutex::default(),
            last_track: AtomicBool::new(false),
            resume_ms: Mutex::new(0),
            error: Mutex::default(),
            wake,
            wanted_rate: AtomicU32::new(0),
        }
    }

    /// Of the track that is being decoded. `None` without one.
    pub fn signal(&self) -> Option<Signal> {
        let engine = lock(&self.engine);
        let playing = engine.playing.as_ref()?;
        Some(Signal {
            format: playing.format,
            rate: playing.rate,
            equalized: engine.equalizer.is_active() || self.equalizer.is_on(),
            normalized: self.normalize.is_on(),
            crossfades: !lock(&self.crossfade).fade().is_zero() || engine.outgoing.is_some(),
        })
    }

    /// From the next start on, everything comes at this rate; `None` for each track's own.
    pub fn want_rate(&self, rate: Option<u32>) {
        self.wanted_rate.store(rate.unwrap_or(0), Ordering::Relaxed);
    }

    fn rate_for(&self, rate: u32) -> u32 {
        match self.wanted_rate.load(Ordering::Relaxed) {
            0 => rate,
            wanted => wanted,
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

    pub fn set_crossfade(&self, settings: CrossfadeSettings) {
        *lock(&self.crossfade) = settings;
        lock(&self.engine).unmixed = None;
    }

    pub fn stop_after_track(&self, on: bool) {
        self.last_track.store(on, Ordering::Relaxed);
    }

    pub fn stops_after_track(&self, queue: &Queue) -> bool {
        self.last_track.load(Ordering::Relaxed) || queue.repeat() == RepeatMode::StopAfterTrack
    }

    /// What plays without a pause when `uid` is over.
    fn after(&self, queue: &Queue, uid: u32) -> Option<Entry> {
        if self.stops_after_track(queue) {
            None
        } else {
            queue.after(uid)
        }
    }

    /// Everything that was to be played has been: move to where playback goes on when the
    /// listener asks, and use up a stop.
    pub fn finished(&self) {
        let mut queue = self.queue();
        let stopped = self.stops_after_track(&queue);
        self.stop_after_track(false);
        if !(stopped && queue.skip_next()) {
            queue.select(0);
        }
    }

    pub fn take_error(&self) -> Option<String> {
        lock(&self.error).take()
    }

    fn blame(&self, message: String) {
        log::warn!("cannot play: {message}");
        *lock(&self.error) = Some(message);
    }

    /// `previous` is what played before a jump, which may be the same download.
    fn open(&self, entry: Entry, at_ms: u64, previous: Option<Relay>) -> Opened {
        let file = match self.tracks.source(entry.track) {
            None => {
                return Opened::Failed(Failure {
                    message: "this track is no longer in the library".into(),
                    network: false,
                });
            }
            Some(Source::Remote(track)) => {
                let wake = Arc::clone(&self.wake);
                return Opened::Coming(Coming {
                    uid: entry.uid,
                    track: entry.track,
                    relay: Relay::open(track, at_ms, previous, wake),
                });
            }
            Some(Source::File(file)) => file,
        };
        match Stream::open(&file, at_ms) {
            Ok(stream) => {
                // A cue sheet's file has the tags of the whole album image.
                let tagged = stream.replay_gain().filter(|_| !file.is_slice());
                let gain = tagged.or_else(|| {
                    let measure = self.normalize.is_on();
                    measure.then(|| self.tracks.measured_gain(entry.track, &file))?
                });
                Opened::Ready(Box::new(Playing {
                    uid: entry.uid,
                    track: entry.track,
                    rate: self.rate_for(stream.rate()),
                    format: stream.format(),
                    audio: self.audio(stream.rate(), Origin::Local(Box::new(stream))),
                    gain,
                }))
            }
            Err(message) => Opened::Failed(Failure {
                message,
                network: false,
            }),
        }
    }

    fn audio(&self, rate: u32, origin: Origin) -> Audio {
        Audio::new(origin, rate, self.wanted_rate.load(Ordering::Relaxed))
    }

    /// What has become of a track that was opened.
    fn settle(&self, opened: Opened) -> Opened {
        let Opened::Coming(coming) = opened else {
            return opened;
        };
        match coming.relay.poll() {
            Poll::Opening => Opened::Coming(coming),
            Poll::Failed(failure) => Opened::Failed(failure),
            Poll::Ready(opened) => Opened::Ready(Box::new(Playing {
                uid: coming.uid,
                track: coming.track,
                audio: self.audio(opened.rate, Origin::Remote(coming.relay)),
                rate: self.rate_for(opened.rate),
                format: opened.format,
                gain: opened.gain,
            })),
        }
    }

    fn drop_all(engine: &mut Engine) -> Option<Playing> {
        engine.staged = None;
        engine.arriving = None;
        engine.upcoming = None;
        engine.lost = None;
        engine.outgoing = None;
        engine.unmixed = None;
        engine.last_uid = None;
        engine.playing.take()
    }

    /// Open the queue's current track `at_ms` into it, skipping over tracks that cannot
    /// be played. The output must have dropped whatever it had buffered.
    pub fn start(&self, at_ms: u64) -> Started {
        let mut engine = lock(&self.engine);
        let entry = self.queue().current();
        let coming = engine.arriving.take().map(|arriving| arriving.coming);
        let before = Self::drop_all(&mut engine)
            .and_then(|playing| Some((playing.track, playing.audio.into_relay()?)))
            .or(coming.map(|coming| (coming.track, coming.relay)))
            .filter(|(track, _)| entry.is_some_and(|entry| entry.track == *track))
            .map(|(_, relay)| relay);
        lock(&self.timeline).reset(0);
        // Not inlined: a guard in the loop header would stay locked for the whole loop.
        engine.tries = self.queue().entries().len();
        self.load(&mut engine, at_ms, before)
    }

    /// The queue's current track plays somewhere else: a renderer fetches it itself, and the
    /// playback head is its position in milliseconds. `false` for an empty queue.
    pub fn present(&self, format: SourceFormat) -> bool {
        let mut engine = lock(&self.engine);
        Self::drop_all(&mut engine);
        engine.pending = AudioSamples::F32(Vec::new());
        engine.offset = 0;
        let entry = self.queue().current();
        let mut timeline = lock(&self.timeline);
        timeline.reset(1000);
        *lock(&self.resume_ms) = 0;
        let Some(entry) = entry else { return false };
        timeline.push(Mark {
            frame: 0,
            uid: entry.uid,
            start_ms: 0,
            format,
        });
        true
    }

    /// What `present` promised has begun: what the file holds.
    pub fn presented(&self, format: SourceFormat) {
        lock(&self.timeline).describe(format);
    }

    /// Move the queue to what follows the current track. `false` at its end or a stop.
    pub fn follow_on(&self) -> bool {
        let mut queue = self.queue();
        let next = queue
            .current()
            .and_then(|current| self.after(&queue, current.uid));
        let index = next.and_then(|next| queue.find(next.uid));
        index.is_some_and(|index| {
            queue.select(index);
            true
        })
    }

    /// Go on with [`start`](Self::start) once the track it waited for is there.
    pub fn arrive(&self) -> Started {
        let mut engine = lock(&self.engine);
        match engine.arriving.take() {
            Some(Arriving { coming, at_ms }) => {
                self.take_up(&mut engine, Opened::Coming(coming), at_ms)
            }
            None => Started::Nothing,
        }
    }

    fn load(&self, engine: &mut Engine, at_ms: u64, previous: Option<Relay>) -> Started {
        let entry = self.queue().current();
        let Some(entry) = entry.filter(|_| engine.tries > 0) else {
            *lock(&self.resume_ms) = 0;
            return Started::Nothing;
        };
        engine.tries -= 1;
        let opened = self.open(entry, at_ms, previous);
        self.take_up(engine, opened, at_ms)
    }

    fn take_up(&self, engine: &mut Engine, opened: Opened, at_ms: u64) -> Started {
        // Shown as the position until there is something to hear.
        *lock(&self.resume_ms) = at_ms;
        match self.settle(opened) {
            Opened::Ready(playing) => {
                *lock(&self.resume_ms) = 0;
                let rate = playing.rate;
                self.reset_output(engine, rate);
                self.begin(engine, *playing, at_ms, false);
                Started::Rate(rate)
            }
            Opened::Coming(coming) => {
                engine.arriving = Some(Arriving { coming, at_ms });
                Started::Waiting
            }
            Opened::Failed(failure) => {
                self.blame(failure.message);
                if failure.network {
                    return Started::Broken;
                }
                if !self.queue().skip_next() {
                    *lock(&self.resume_ms) = 0;
                    return Started::Nothing;
                }
                self.load(engine, 0, None)
            }
        }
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
        let rate = staged.rate;
        self.reset_output(&mut engine, rate);
        self.begin(&mut engine, staged, 0, false);
        Some(rate)
    }

    /// After [`Rendered::Broken`], with everything played out at `position_ms`: keep the
    /// place for the next start. That is the next track if this one was over.
    pub fn give_up(&self, position_ms: u64) {
        let lost = lock(&self.engine).lost;
        let at_next = lost.is_some_and(|uid| {
            let mut queue = self.queue();
            let index = queue.find(uid);
            index.is_some_and(|index| queue.select(index))
        });
        self.unload(if at_next { 0 } else { position_ms });
    }

    /// The network came or changed: tracks that lost their server try again at once.
    pub fn nudge(&self) {
        let engine = lock(&self.engine);
        let playing = engine
            .playing
            .as_ref()
            .and_then(|playing| playing.audio.relay());
        let arriving = engine.arriving.as_ref().map(|a| &a.coming.relay);
        let upcoming = engine.upcoming.as_ref().map(|coming| &coming.relay);
        for relay in [playing, arriving, upcoming].into_iter().flatten() {
            relay.nudge();
        }
    }

    /// Whether what plays comes over the network right now.
    pub fn is_streaming(&self) -> bool {
        let engine = lock(&self.engine);
        let playing = engine.playing.as_ref();
        engine.arriving.is_some()
            || playing
                .and_then(|playing| playing.audio.relay())
                .is_some_and(|relay| relay.unfinished().is_some())
    }

    fn reset_output(&self, engine: &mut Engine, rate: u32) {
        engine.rate = rate;
        engine.written = 0;
        engine.offset = 0;
        engine.look_at = 0;
        engine.pending = AudioSamples::F32(Vec::new());
        lock(&self.timeline).reset(rate);
        lock(&self.tap).reset(rate);
    }

    fn begin(&self, engine: &mut Engine, playing: Playing, at_ms: u64, continuous: bool) {
        engine
            .gain
            .set_track(loudness::factor(playing.gain), continuous);
        lock(&self.timeline).push(Mark {
            frame: engine.written,
            uid: playing.uid,
            start_ms: at_ms,
            format: playing.format,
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
            let stopped = match self.decode(engine) {
                Decoded::Block => continue,
                Decoded::Wait => Rendered::Waiting,
                Decoded::Broken => Rendered::Broken,
                Decoded::Over => match self.follow(engine) {
                    Some(stopped) => stopped,
                    None => continue,
                },
            };
            if filled == 0 {
                return stopped;
            }
            break;
        }
        if self.tapping.load(Ordering::Relaxed) {
            lock(&self.tap).push(&out[..filled], engine.written);
        }
        Rendered::Frames(filled / 2)
    }

    /// Decode and process the next block into `pending`.
    fn decode(&self, engine: &mut Engine) -> Decoded {
        self.look_ahead(engine);
        self.begin_crossfade(engine);
        let AudioSamples::F32(block) = &mut engine.pending else {
            return Decoded::Over;
        };
        let Some(playing) = &mut engine.playing else {
            block.clear();
            return Decoded::Over;
        };
        match playing.audio.next(block) {
            Next::Block => {}
            Next::Wait => return Decoded::Wait,
            Next::End => {
                engine.playing = None;
                return Decoded::Over;
            }
            Next::Broken(failure) => {
                block.clear();
                self.blame(failure.message);
                if failure.network {
                    return Decoded::Broken;
                }
                engine.playing = None;
                return Decoded::Over;
            }
        }
        engine.gain.process(&mut engine.pending, 2);
        if let Some(outgoing) = &mut engine.outgoing {
            outgoing.mix_under(engine.pending.f32_mut());
            if outgoing.ramp.is_done() {
                engine.outgoing = None;
            }
        }
        if engine.equalizer.prepare(engine.rate, 2) {
            engine.equalizer.process(engine.pending.f32_mut());
        }
        Decoded::Block
    }

    /// Have the next track ready in time if it comes from a server.
    fn look_ahead(&self, engine: &mut Engine) {
        if engine.written < engine.look_at {
            return;
        }
        let Some(playing) = &engine.playing else {
            return;
        };
        let rate = u64::from(engine.rate);
        engine.look_at = engine.written + LOOK_AHEAD_EVERY_SECONDS * rate;
        let next = {
            let queue = self.queue();
            self.after(&queue, playing.uid)
        };
        let Some(next) = next.filter(|next| next.uid != playing.uid) else {
            return;
        };
        self.tracks.look_ahead(playing.track, next.track);
        let early = OPEN_EARLY + lock(&self.crossfade).fade();
        let near = playing
            .audio
            .remaining()
            .is_some_and(|left| left < early.as_secs() * rate);
        let open = engine.upcoming.as_ref().map(|coming| coming.uid);
        if near && open != Some(next.uid) {
            engine.upcoming = match self.tracks.source(next.track) {
                Some(Source::Remote(track)) => Some(Coming {
                    uid: next.uid,
                    track: next.track,
                    relay: Relay::open(track, 0, None, Arc::clone(&self.wake)),
                }),
                _ => None,
            };
        }
    }

    /// The track that follows, opened ahead or now.
    fn open_next(&self, engine: &mut Engine, next: Entry) -> Opened {
        match engine.upcoming.take().filter(|c| c.uid == next.uid) {
            Some(coming) => self.settle(Opened::Coming(coming)),
            None => self.settle(self.open(next, 0, None)),
        }
    }

    /// Near the end of a track, start the next one under it. The one that comes in is the
    /// current one from here on.
    fn begin_crossfade(&self, engine: &mut Engine) {
        let settings = *lock(&self.crossfade);
        let fade = settings.fade();
        if fade.is_zero() || engine.outgoing.is_some() {
            return;
        }
        let Some(playing) = &engine.playing else {
            return;
        };
        let Some(left) = playing.audio.remaining() else {
            return;
        };
        let left = Duration::from_secs_f64(left as f64 / f64::from(engine.rate));
        if left > fade {
            return;
        }
        let next = {
            let queue = self.queue();
            if queue.repeat() == RepeatMode::One {
                return;
            }
            self.after(&queue, playing.uid)
        };
        let Some(next) = next.filter(|next| next.uid != playing.uid) else {
            return;
        };
        if engine.unmixed == Some(next.uid) {
            return;
        }
        // The rule for whole tracks, though this one may have been entered near its end.
        let whole = |track| Duration::from_millis(self.tracks.length_ms(track));
        let fade = fade_length(fade, whole(playing.track), whole(next.track));
        if fade.is_some_and(|fade| left > fade) {
            return;
        }
        let coming = engine.upcoming.as_ref();
        if coming.is_some_and(|c| c.uid == next.uid && matches!(c.relay.poll(), Poll::Opening)) {
            return; // A shorter fade if it is there soon, none if not.
        }
        engine.unmixed = Some(next.uid);
        if settings.keep_albums_gapless && self.tracks.continues(playing.track, next.track) {
            return;
        }
        let Some(length) = fade
            .map(|fade| fade.min(left))
            .filter(|fade| *fade >= MIN_FADE)
        else {
            return;
        };
        // At another rate it was opened for nothing, but only once per track.
        let incoming = match self.open_next(engine, next) {
            Opened::Ready(incoming) if incoming.rate == engine.rate => *incoming,
            Opened::Coming(coming) => {
                engine.unmixed = None;
                engine.upcoming = Some(coming);
                return;
            }
            Opened::Ready(incoming) => {
                let (uid, track) = (incoming.uid, incoming.track);
                engine.upcoming =
                    incoming
                        .audio
                        .into_relay()
                        .map(|relay| Coming { uid, track, relay });
                return;
            }
            Opened::Failed(failure) => {
                log::warn!("no crossfade: {}", failure.message);
                return;
            }
        };
        let fresh = GainStage::new(Arc::clone(&self.normalize));
        if let Some(playing) = engine.playing.take() {
            engine.outgoing = Some(Outgoing {
                audio: playing.audio,
                gain: std::mem::replace(&mut engine.gain, fresh),
                block: Vec::new(),
                pending: Vec::new(),
                over: false,
                ramp: Ramp::new(length, engine.rate),
            });
        }
        self.begin(engine, incoming, 0, false);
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
                engine.last_uid.and_then(|uid| self.after(&queue, uid))
            };
            let Some(next) = next else { break };
            match self.open_next(engine, next) {
                Opened::Ready(playing) if playing.rate == engine.rate => {
                    self.begin(engine, *playing, 0, true);
                    return None;
                }
                Opened::Ready(playing) => {
                    engine.last_uid = Some(playing.uid);
                    engine.staged = Some(*playing);
                    return Some(Rendered::Switch);
                }
                Opened::Coming(coming) => {
                    engine.upcoming = Some(coming);
                    return Some(Rendered::Waiting);
                }
                Opened::Failed(failure) => {
                    self.blame(failure.message);
                    if failure.network {
                        engine.lost = Some(next.uid);
                        return Some(Rendered::Broken);
                    }
                    engine.last_uid = Some(next.uid);
                }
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
        let follows = |pair: &[u32]| self.after(&queue, pair[0]).map(|e| e.uid) == Some(pair[1]);
        let over = engine.playing.is_none()
            && engine.staged.is_none()
            && engine.upcoming.is_none()
            && engine.lost.is_none();
        !chain.windows(2).all(follows)
            || (over
                && chain
                    .last()
                    .is_some_and(|&last| self.after(&queue, last).is_some()))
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
        let playing = Self::drop_all(&mut engine);
        if let Some(relay) = playing.and_then(|playing| playing.audio.into_relay()) {
            relay.retire();
        }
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

    pub fn set_modes(&self, shuffle: bool, repeat: RepeatMode) {
        let mut queue = self.queue();
        queue.set_repeat(repeat);
        queue.set_shuffle(shuffle, random_seed());
    }

    /// Only a visible spectrum pays for keeping the samples around.
    pub fn set_tapping(&self, on: bool) {
        self.tapping.store(on, Ordering::Relaxed);
        if !on {
            lock(&self.tap).ring = Vec::new();
        }
    }

    /// Hand the stretch that is audible at `head` to `analyzer` and return its rate. `None`
    /// while paused or before anything was kept, which lets a curve fall.
    pub fn hear(&self, head: Option<u64>, analyzer: &mut Analyzer) -> Option<u32> {
        let head = head?;
        let tap = lock(&self.tap);
        (tap.rate > 0 && !tap.ring.is_empty()).then(|| {
            tap.read(head, analyzer.signal_tail_mut(tap.rate));
            tap.rate
        })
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
        let files = Files(files.iter().cloned().collect());
        let player = Player::new(Arc::new(files), Arc::new(|| {}));
        let source = Default::default();
        player.queue().replace(&[1, 2, 3], start, false, source);
        player
    }

    struct Files(HashMap<i64, PathBuf>);

    impl Tracks for Files {
        fn source(&self, id: i64) -> Option<Source> {
            self.0.get(&id).map(|path| {
                Source::File(TrackFile {
                    path: path.clone(),
                    start_ms: 0,
                    duration_ms: None,
                })
            })
        }

        fn length_ms(&self, id: i64) -> u64 {
            let bytes = std::fs::metadata(&self.0[&id]).unwrap().len();
            bytes * 1000 / 4 / u64::from(RATE)
        }

        fn continues(&self, current: i64, next: i64) -> bool {
            current == 2 && next == 3
        }

        fn measured_gain(&self, track: i64, _: &TrackFile) -> Option<ReplayGain> {
            (track == 2).then_some(ReplayGain {
                gain_db: -20.0,
                peak: None,
            })
        }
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
        assert_eq!(player.start(0), Started::Rate(RATE));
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
        player.queue().set_repeat(RepeatMode::All);
        assert_eq!(player.start(0), Started::Nothing);
        assert_eq!(player.render(&mut [0.0; 64]), Rendered::End);
    }

    #[test]
    fn an_edit_behind_the_decoder_is_noticed() {
        let player = player(&ramps("stale", [RATE; 3]), 0);
        player.start(0);
        player.render(&mut [0.0; 1_000]);
        assert!(!player.is_stale());
        player.queue().enqueue(&[1], false, false);
        assert!(
            !player.is_stale(),
            "nothing past the current track is out yet"
        );
        for _ in 0..12 {
            player.render(&mut [0.0; 1_000]);
        }
        assert!(!player.is_stale());
        player.queue().enqueue(&[3], true, false);
        assert!(player.is_stale());
    }

    #[test]
    fn appending_after_the_end_was_decoded_is_noticed() {
        let player = player(&ramps("append", [RATE; 3]), 2);
        player.start(0);
        drain(&player);
        assert!(!player.is_stale());
        player.queue().enqueue(&[1], false, false);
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
        let mut analyzer = Analyzer::new();
        analyzer.set_points(128);
        let rate = player.hear(Some(12_000), &mut analyzer);
        assert_eq!(rate, Some(RATE));
        analyzer.update_with(rate, 0.1, false, true);
        assert!(analyzer.levels().iter().any(|&level| level > -60.0));
        assert_eq!(player.hear(None, &mut analyzer), None);
    }

    /// Six seconds of one value per track, so a mix can be read off.
    fn levels(name: &str) -> Vec<(i64, PathBuf)> {
        let dir = scratch_dir(name);
        (1..=3)
            .map(|i| {
                let path = dir.join(format!("{i}.wav"));
                write_wav(&path, RATE, 6 * RATE as usize, move |_| i * 1_000);
                (i64::from(i), path)
            })
            .collect()
    }

    fn fading(secs: f32) -> CrossfadeSettings {
        CrossfadeSettings {
            secs,
            keep_albums_gapless: true,
        }
    }

    #[test]
    fn a_crossfade_overlaps_two_tracks_but_not_an_album() {
        let player = player(&levels("fade"), 0);
        player.set_crossfade(fading(1.5));
        player.start(0);
        let (heard, end) = drain(&player);
        assert_eq!(end, Rendered::End);
        let rate = RATE as usize;
        let short = 18 * rate - heard.len();
        assert!(short > rate && short <= rate * 3 / 2, "{short}");
        assert_eq!(heard[5 * rate / 2], 1_000);
        // Half way through, both are heard at equal power.
        let middle = 6 * rate - short / 2;
        assert!(
            (2_050..=2_200).contains(&heard[middle]),
            "{}",
            heard[middle]
        );
        assert_eq!(heard[7 * rate], 2_000);
        // The next one is current from where it starts.
        assert!(player.advance((6 * rate - short) as u64));
        assert_eq!(player.now(6 * u64::from(RATE)).unwrap().index, 1);
        assert!(!player.is_stale());
    }

    #[test]
    fn a_fade_is_never_most_of_a_track() {
        let player = player(&levels("fade-long"), 0);
        player.set_crossfade(fading(12.0));
        player.start(0);
        let (heard, _) = drain(&player);
        let rate = RATE as usize;
        let short = 18 * rate - heard.len();
        assert!(short > rate && short <= 2 * rate, "{short}");
        assert_eq!(heard[3 * rate], 1_000);
    }

    #[test]
    fn stopping_after_a_track_waits_at_the_next_one() {
        let player = player(&ramps("stop", [RATE; 3]), 0);
        player.set_crossfade(fading(3.0));
        player.stop_after_track(true);
        player.start(0);
        let (heard, end) = drain(&player);
        assert_eq!((heard.len(), end), (5_000, Rendered::End));
        assert!(!player.is_stale());
        player.finished();
        assert_eq!(player.queue().position(), 1);
        player.start(0);
        assert_eq!(drain(&player).0.len(), 10_000, "the stop is used up");
        player.finished();
        assert_eq!(player.queue().position(), 0);
        player.queue().set_repeat(RepeatMode::StopAfterTrack);
        player.start(0);
        assert_eq!(drain(&player).0.len(), 5_000);
        player.finished();
        assert_eq!(player.queue().position(), 1);
    }

    #[test]
    fn an_untagged_track_plays_at_its_measured_loudness() {
        let player = player(&levels("measured"), 0);
        player.normalize(true);
        player.start(0);
        let (heard, _) = drain(&player);
        assert_eq!(heard[RATE as usize], 1_000);
        let quiet = heard[7 * RATE as usize];
        assert!((190..=210).contains(&quiet), "{quiet}");
    }

    #[test]
    fn unloading_keeps_the_place() {
        let player = player(&ramps("unload", [RATE; 3]), 1);
        player.start(0);
        player.unload(40);
        assert_eq!(player.now(0).unwrap().position_ms, 40);
    }
}
