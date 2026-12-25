//! A track that comes over the network: opened, decoded and kept a few seconds ahead by a
//! thread of its own, so that the output never waits for a server.
//!
//! The thread sleeps once it is ahead, so a paused track costs nothing. When the connection
//! goes, it picks up where it was, and only a server that stays away ends the track.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use audio_common::ReplayGain;
use audio_decoder::Decoder;
use music_library::remote;
use online::remote_media::{RemoteMedia, StreamControl};
use online::servers::RemoteError;

use crate::network::describe;
use crate::stream::{Next, SourceFormat, Stream, TrackFile};

/// Decoded music kept ready. The whole file is being downloaded behind it.
const AHEAD_SECONDS: usize = 3;
/// What has to be there before a track that waited goes on.
const ENOUGH_SECONDS: usize = 1;
/// How long a track the listener just chose may take to answer.
const FIRST_PATIENCE: Duration = Duration::from_secs(10);
/// How long a track that was playing waits for the network to come back.
const PATIENCE: Duration = Duration::from_secs(180);
const RETRY_MIN: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(20);
/// Failures in a row that are not the network's, before the track is given up.
const REOPENS: u32 = 3;

/// Whether the phone has any network at all.
pub type Connected = Arc<dyn Fn() -> bool + Send + Sync>;

/// Why nothing will come although there is a network, for as long as it is so.
pub type Held = Arc<dyn Fn() -> Option<String> + Send + Sync>;

#[derive(Clone)]
pub struct RemoteTrack {
    /// Where it can be had, best first, with where in the file it starts.
    pub places: Vec<(String, u64)>,
    pub duration_ms: Option<u64>,
    pub media: RemoteMedia,
    pub connected: Connected,
    pub held: Held,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub message: String,
    /// The server is out of reach: other tracks of it would fail just the same.
    pub network: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Opened {
    pub rate: u32,
    pub format: SourceFormat,
    pub gain: Option<ReplayGain>,
}

pub enum Poll {
    Opening,
    Ready(Opened),
    Failed(Failure),
}

#[derive(Default)]
struct State {
    opened: Option<Opened>,
    blocks: VecDeque<Vec<f32>>,
    /// Frames in `blocks`.
    ready: usize,
    /// Frames left in the track as far as the file says, those in `blocks` included.
    remaining: Option<u64>,
    ended: bool,
    failure: Option<Failure>,
    /// The output ran dry and wants to hear when to go on.
    waited_for: bool,
    closed: bool,
    nudged: bool,
    control: Option<Arc<dyn StreamControl>>,
}

impl State {
    fn over(&self) -> bool {
        self.ended || self.failure.is_some()
    }

    fn enough(&self) -> bool {
        let rate = self.opened.map_or(0, |opened| opened.rate as usize);
        self.over() || (rate > 0 && self.ready >= rate * ENOUGH_SECONDS)
    }
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Change the state, and tell the output if that is what it waits for.
    fn update(&self, change: impl FnOnce(&mut State)) {
        let wake = {
            let mut state = self.lock();
            change(&mut state);
            let wake = state.waited_for && state.enough() && !state.closed;
            if wake {
                state.waited_for = false;
            }
            wake
        };
        if wake {
            (self.wake)();
        }
    }

    fn closed(&self) -> bool {
        self.lock().closed
    }

    /// Sleep for `time`, or until the network changed or the track is dropped.
    fn rest(&self, time: Duration) {
        let state = self.lock();
        let idle = |state: &mut State| !state.closed && !state.nudged;
        let (mut state, _) = self
            .changed
            .wait_timeout_while(state, time, idle)
            .unwrap_or_else(PoisonError::into_inner);
        state.nudged = false;
    }
}

pub struct Relay {
    shared: Arc<Shared>,
    track: RemoteTrack,
}

impl Drop for Relay {
    fn drop(&mut self) {
        let control = {
            let mut state = self.shared.lock();
            state.closed = true;
            state.control.take()
        };
        self.shared.changed.notify_all();
        if let Some(control) = control {
            control.abort();
        }
    }
}

impl Relay {
    /// Start fetching `track` at `at_ms`. `previous` is the same track from before a jump: it
    /// is let go once the new one holds on to the download they share.
    pub fn open(
        track: RemoteTrack,
        at_ms: u64,
        previous: Option<Relay>,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::default(),
            changed: Condvar::new(),
            wake,
        });
        let job = Job {
            shared: Arc::clone(&shared),
            track: track.clone(),
            chosen: previous.is_none(),
        };
        let spawned = std::thread::Builder::new()
            .name("relay".into())
            .spawn(move || {
                if let Some(previous) = previous {
                    job.hold();
                    drop(previous);
                }
                job.run(at_ms);
            });
        if let Err(error) = spawned {
            shared.lock().failure = Some(Failure {
                message: error.to_string(),
                network: false,
            });
        }
        Self { shared, track }
    }

    /// Whether it can be played now. If it cannot, `wake` is called when it can, or when it
    /// turns out that it never will.
    pub fn poll(&self) -> Poll {
        let mut state = self.shared.lock();
        match (&state.opened, &state.failure) {
            (Some(opened), _) if state.enough() && (state.ready > 0 || state.failure.is_none()) => {
                Poll::Ready(*opened)
            }
            (_, Some(failure)) => Poll::Failed(failure.clone()),
            _ => {
                state.waited_for = true;
                Poll::Opening
            }
        }
    }

    /// Replace `out` with the next stretch of stereo samples.
    pub fn next(&self, out: &mut Vec<f32>) -> Next {
        out.clear();
        let mut state = self.shared.lock();
        if state.waited_for && !state.enough() {
            return Next::Wait;
        }
        let Some(block) = state.blocks.pop_front() else {
            if let Some(failure) = &state.failure {
                return Next::Broken(failure.clone());
            }
            if state.ended {
                return Next::End;
            }
            state.waited_for = true;
            return Next::Wait;
        };
        let frames = block.len() / 2;
        state.ready -= frames;
        state.remaining = state
            .remaining
            .map(|left| left.saturating_sub(frames as u64));
        let low = state
            .opened
            .is_some_and(|o| state.ready < o.rate as usize * AHEAD_SECONDS / 2);
        drop(state);
        if low {
            self.shared.changed.notify_all();
        }
        *out = block;
        Next::Block
    }

    pub fn remaining(&self) -> Option<u64> {
        self.shared.lock().remaining
    }

    /// The network came or changed: try again now.
    pub fn nudge(&self) {
        self.shared.lock().nudged = true;
        self.shared.changed.notify_all();
    }

    /// Where it comes from, if it is still being fetched.
    pub fn unfinished(&self) -> Option<&str> {
        let (place, _) = self.track.places.first()?;
        (!self.track.media.is_cached(Path::new(place))).then_some(place)
    }

    /// Let go of it, but let the download that has begun come to its end.
    pub fn retire(self) {
        if let Some(place) = self.unfinished() {
            let (media, place) = (self.track.media.clone(), place.to_string());
            net_runtime::handle().spawn_blocking(move || {
                media.prefetch(&place);
                drop(self);
            });
        }
    }
}

/// The working half, on its own thread.
struct Job {
    shared: Arc<Shared>,
    track: RemoteTrack,
    /// Not a jump within a track that was playing.
    chosen: bool,
}

struct Source {
    stream: Stream,
    /// While it is being downloaded.
    control: Option<Arc<dyn StreamControl>>,
    place: String,
}

impl Job {
    fn hold(&self) {
        if let Some((place, _)) = self.track.places.first()
            && RemoteMedia::can_stream(Path::new(place))
        {
            self.track.media.prefetch(place);
        }
    }

    fn run(self, at_ms: u64) {
        let mut position_ms = at_ms as f64;
        let mut trouble: Option<Instant> = None;
        let mut pause = RETRY_MIN;
        let mut failures = 0;
        while !self.shared.closed() {
            let failure = match self.open(position_ms as u64) {
                Ok(source) => {
                    let rate = source.stream.rate();
                    let (played, result) = self.relay(source);
                    if played > 0 {
                        trouble = None;
                        pause = RETRY_MIN;
                        failures = 0;
                    }
                    position_ms += played as f64 * 1000. / f64::from(rate);
                    match result {
                        Ok(()) => return self.shared.update(|state| state.ended = true),
                        Err(failure) => failure,
                    }
                }
                Err(failure) => failure,
            };
            if self.shared.closed() {
                return;
            }
            log::warn!("server track: {}", failure.message);
            failures += u32::from(!failure.network);
            let began = *trouble.get_or_insert_with(Instant::now);
            let first = self.chosen && self.shared.lock().opened.is_none();
            let patience = if first { FIRST_PATIENCE } else { PATIENCE };
            let held = (self.track.held)();
            let hopeless = if held.is_some() {
                true
            } else if failure.network {
                began.elapsed() + pause > patience || (first && !(self.track.connected)())
            } else {
                first || failures > REOPENS
            };
            if hopeless {
                let network = failure.network || held.is_some();
                let message = if let Some(reason) = held {
                    reason
                } else if failure.network {
                    describe(&RemoteError::Unreachable(failure.message))
                } else {
                    failure.message
                };
                let failure = Failure { message, network };
                return self.shared.update(|state| state.failure = Some(failure));
            }
            self.shared.rest(pause);
            pause = (pause * 2).min(RETRY_MAX);
        }
    }

    fn open(&self, at_ms: u64) -> Result<Source, Failure> {
        let mut worst = Failure {
            message: i18n::strings().unknown.to_string(),
            network: false,
        };
        for (place, start_ms) in &self.track.places {
            let slice = TrackFile {
                path: PathBuf::from(place),
                start_ms: *start_ms,
                duration_ms: self.track.duration_ms,
            };
            match self.open_place(&slice, at_ms) {
                Ok(opened) => return Ok(opened),
                Err(message) => {
                    let network = self.is_network(place);
                    if network || !worst.network {
                        worst = Failure { message, network };
                    }
                }
            }
            if self.shared.closed() {
                break;
            }
        }
        Err(worst)
    }

    fn open_place(&self, slice: &TrackFile, at_ms: u64) -> Result<Source, String> {
        let media = &self.track.media;
        if !media.is_cached(&slice.path) && RemoteMedia::can_stream(&slice.path) {
            let pending = media.open_stream(&slice.path)?;
            let control = Arc::clone(&pending.control);
            {
                let mut state = self.shared.lock();
                if state.closed {
                    return Err("no longer wanted".into());
                }
                state.control = Some(Arc::clone(&control));
            }
            let opened = Stream::from_decoder(
                || Decoder::open_stream(pending.stream, Some(&pending.extension)),
                slice,
                at_ms,
            );
            return match opened {
                Ok(stream) => Ok(Source {
                    stream,
                    control: Some(control),
                    place: slice.path.to_string_lossy().into_owned(),
                }),
                Err(error) => Err(control.failure().unwrap_or(error)),
            };
        }
        let file = TrackFile {
            path: media.resolve(&slice.path, &|| self.shared.closed())?,
            ..slice.clone()
        };
        Ok(Source {
            stream: Stream::open(&file, at_ms)?,
            control: None,
            place: slice.path.to_string_lossy().into_owned(),
        })
    }

    /// Whether the server cannot be reached, rather than refusing this one track.
    fn is_network(&self, place: &str) -> bool {
        !(self.track.connected)()
            || remote::parse(place)
                .and_then(|reference| self.track.media.ping(reference.source_id))
                .is_some_and(|answer| matches!(answer, Err(RemoteError::Unreachable(_))))
    }

    /// Decode into the shared blocks until the track is over. Returns the frames decoded.
    fn relay(&self, source: Source) -> (u64, Result<(), Failure>) {
        let Source {
            mut stream,
            control,
            place,
        } = source;
        let rate = stream.rate();
        let opened = Opened {
            rate,
            format: stream.format(),
            gain: stream
                .replay_gain()
                .filter(|_| self.track.duration_ms.is_none()),
        };
        let mut fits = true;
        self.shared.update(|state| {
            fits = state.opened.is_none_or(|before| before.rate == rate);
            state.opened.get_or_insert(opened);
        });
        let failed = |message: String, network: bool| Err(Failure { message, network });
        if !fits {
            return (0, failed("the file changed on the server".into(), false));
        }
        let full = rate as usize * AHEAD_SECONDS;
        let mut played = 0;
        loop {
            let mut block = Vec::new();
            let more = stream.next(&mut block);
            if self.shared.closed() {
                return (played, Ok(()));
            }
            // A broken connection can look like the end of the file to a decoder.
            let lost = control.as_ref().and_then(|control| control.failure());
            match (more, lost) {
                (Ok(true), _) => {}
                (Ok(false), None) => return (played, Ok(())),
                (_, Some(message)) => {
                    return (played, failed(message, self.is_network(&place)));
                }
                (Err(message), None) => return (played, failed(message, false)),
            }
            let frames = block.len() / 2;
            played += frames as u64;
            let left = stream.remaining();
            self.shared.update(|state| {
                state.ready += frames;
                state.blocks.push_back(block);
                state.remaining = left.map(|left| left + state.ready as u64);
            });
            let state = self.shared.lock();
            if state.ready >= full {
                // Woken at half, so that it decodes in bursts and the processor can sleep.
                let ahead = |state: &mut State| !state.closed && state.ready >= full / 2;
                drop(
                    self.shared
                        .changed
                        .wait_while(state, ahead)
                        .unwrap_or_else(PoisonError::into_inner),
                );
            }
        }
    }
}
