//! Playing on something else in the network: an AirPlay speaker, a Chromecast or a DLNA
//! renderer, all through the `cast` crate the desktop uses.
//!
//! A speaker is another output for the same player: `Player.java` hands it the samples it
//! would hand to the phone. A renderer fetches the track itself and is only told what to do.
//! Java's playback thread stays in charge: it learns by the `cast` event that there is
//! [`news`](Casting::news), and it alone calls [`take`](Casting::take) and
//! [`leave`](Casting::leave), so that a switch never meets a track change half way.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use audio_common::{AudioBatch, AudioSamples, ChannelCount, Metadata};
use audio_sink::{AudioOutput, EngineOutput, FadeEvent};
use cast::{
    AIRPLAY_RATE, AirPlayOutput, ConnectError, Discovery, MediaServer, Receiver, RemoteCommand,
    Session, SessionEvent,
};
use i18n::cast_strings;
use online::cast_media::{self, CastTrack, Shown, StreamBackend};
use online::remote_media::{PendingStream, RemoteMedia};
use serde_json::{Value, json};

use crate::app::lock;
use crate::events;
use crate::library::Library;
use crate::player::Player;
use crate::prefs::Store;
use crate::stream::SourceFormat;

/// How long the picker says that it is looking.
const SEARCH: Duration = Duration::from_secs(6);
const REFRESH_EVERY: Duration = Duration::from_secs(20);
/// A speaker starts no louder than this.
const START_VOLUME: f32 = 0.5;
const FADE_MS: u32 = 120;
/// For the last of a fade to reach the sender.
const FADE_WAIT: Duration = Duration::from_millis(300);
/// A renderer that reports a position this far from where it should be was moved.
const JUMP_MS: u64 = 1_500;

impl StreamBackend for Library {
    fn locators(&self, track_id: i64) -> Vec<(String, i64)> {
        use music_library::LibraryRepository;
        self.repo().playback_locators(track_id).unwrap_or_default()
    }

    fn cached(&self, locator: &Path) -> Option<PathBuf> {
        self.media.cached(locator)
    }

    fn can_stream(&self, locator: &Path) -> bool {
        RemoteMedia::can_stream(locator)
    }

    fn download(&self, locator: &Path, abandoned: &dyn Fn() -> bool) -> Result<PathBuf, String> {
        self.media.resolve(locator, abandoned)
    }

    fn open_stream(&self, locator: &Path) -> Result<PendingStream, String> {
        self.media.open_stream(locator)
    }

    fn unreachable(&self, locator: &str) -> Option<String> {
        let source = music_library::remote::parse(locator)?.source_id;
        let down = self.media.ping(source)?.err()?;
        Some(crate::network::describe(&down))
    }
}

/// An AirPlay speaker as the output of the player.
pub struct Speaker {
    output: Arc<AirPlayOutput>,
    /// Frames handed over since the last flush.
    written: AtomicU64,
    /// The playback head never goes back between two flushes.
    head: AtomicU64,
    /// Paused by a fade, which the next start undoes.
    faded: AtomicBool,
}

impl Speaker {
    fn new(output: Arc<AirPlayOutput>) -> Self {
        Self {
            output,
            written: AtomicU64::new(0),
            head: AtomicU64::new(0),
            faded: AtomicBool::new(false),
        }
    }

    /// Take as many stereo frames as there is room for.
    pub fn write(&self, stereo: &[f32]) -> usize {
        let frames = self.output.room().min(stereo.len() / 2);
        if frames == 0 {
            return 0;
        }
        let batch = AudioBatch {
            data: AudioSamples::F32(stereo[..frames * 2].to_vec()),
            metadata: Metadata {
                sample_rate: AIRPLAY_RATE,
                channels: ChannelCount::Stereo,
                bit_depth: 32,
            },
        };
        let taken = self.output.write(&batch) / 2;
        self.written.fetch_add(taken as u64, Ordering::AcqRel);
        taken
    }

    /// Written, but not heard yet.
    fn pending(&self) -> u64 {
        (self.output.pending().as_secs_f64() * f64::from(AIRPLAY_RATE)) as u64
    }

    fn head(&self) -> u64 {
        let written = self.written.load(Ordering::Acquire);
        let now = written.saturating_sub(self.pending());
        self.head.fetch_max(now, Ordering::AcqRel).max(now)
    }

    fn play(&self) {
        if self.faded.swap(false, Ordering::AcqRel) {
            self.output.begin_fade(Some(0.), 1., FADE_MS);
        }
        self.output.resume();
    }

    fn pause(&self) {
        if !self.output.is_playing() {
            return;
        }
        self.output.begin_fade(None, 0., FADE_MS);
        self.faded.store(true, Ordering::Release);
        let until = Instant::now() + FADE_WAIT;
        while self.output.take_fade_event() != Some(FadeEvent::FadedOut) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(8));
        }
        self.output.pause();
    }

    fn flush(&self) {
        self.output.reset_fade();
        self.faded.store(false, Ordering::Release);
        self.output.clear();
        self.written.store(0, Ordering::Release);
        self.head.store(0, Ordering::Release);
    }
}

/// Where a renderer is in its track, going on by itself between two reports.
#[derive(Debug, Clone, Copy)]
struct Clock {
    ms: u64,
    at: Instant,
    running: bool,
}

impl Clock {
    fn new(ms: u64, running: bool) -> Self {
        Self {
            ms,
            at: Instant::now(),
            running,
        }
    }

    fn now(&self) -> u64 {
        if self.running {
            self.ms + self.at.elapsed().as_millis() as u64
        } else {
            self.ms
        }
    }
}

struct Renderer {
    session: Arc<Session>,
    /// Counts the loads, so that one which was overtaken gives up.
    loads: Arc<AtomicU64>,
    clock: Mutex<Clock>,
    /// The device has our track.
    loaded: AtomicBool,
}

#[derive(Clone)]
enum Target {
    Phone,
    Speaker(Arc<Speaker>),
    Renderer(Arc<Renderer>),
}

/// What Java can tell a speaker or a renderer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Play,
    Pause,
    Flush,
    /// Paused for a while: let go of what can be had again.
    Rest,
}

impl Order {
    pub fn from_code(code: i32) -> Self {
        match code {
            0 => Self::Play,
            1 => Self::Pause,
            2 => Self::Flush,
            _ => Self::Rest,
        }
    }
}

#[derive(Default)]
struct Search {
    discovery: Option<Discovery>,
    /// Those found last stay to choose from after the search is over.
    found: Vec<Receiver>,
    refreshed: Option<Instant>,
    looking_until: Option<Instant>,
}

#[derive(Default)]
struct State {
    connecting: Option<Receiver>,
    /// Connected, and waiting for the playback thread to move over.
    ready: Option<(Receiver, Connected, Option<f32>)>,
    active: Option<Receiver>,
    volume: Option<f32>,
    /// Which target the news are from: those of one that was left are dropped.
    turn: u64,
}

enum Connected {
    Speaker(Arc<AirPlayOutput>),
    Renderer(Session),
}

pub struct Casting {
    library: Arc<Library>,
    player: Arc<Player>,
    settings: Arc<Store>,
    search: Mutex<Search>,
    state: Mutex<State>,
    target: Mutex<Target>,
    server: Mutex<Option<Arc<MediaServer>>>,
    news: Arc<Mutex<Vec<Value>>>,
    /// The newest track a speaker is to show; a slow lookup of an older one is dropped.
    shown: Arc<Mutex<u64>>,
    this: std::sync::Weak<Self>,
}

fn kind(receiver: &Receiver) -> &'static str {
    match receiver.kind {
        cast::ReceiverKind::Chromecast => "Chromecast",
        cast::ReceiverKind::AirPlay => "AirPlay",
        cast::ReceiverKind::Dlna => "DLNA",
    }
}

fn describe(receiver: &Receiver) -> Value {
    json!({ "id": receiver.id, "name": receiver.name, "kind": kind(receiver) })
}

impl Casting {
    pub fn new(library: Arc<Library>, player: Arc<Player>, settings: Arc<Store>) -> Arc<Self> {
        Arc::new_cyclic(|this| Self {
            library,
            player,
            settings,
            search: Mutex::default(),
            state: Mutex::default(),
            target: Mutex::new(Target::Phone),
            server: Mutex::default(),
            news: Arc::default(),
            shown: Arc::default(),
            this: this.clone(),
        })
    }

    fn target(&self) -> Target {
        lock(&self.target).clone()
    }

    fn tell(&self, news: Value) {
        lock(&self.news).push(news);
        events::cast();
    }

    /// What happened since the last call, oldest first.
    pub fn news(&self) -> Value {
        Value::Array(std::mem::take(&mut *lock(&self.news)))
    }

    // Finding devices.

    /// Look for devices while the picker is open. Java holds the multicast lock meanwhile.
    pub fn search(&self) {
        if !self.settings.with(|s| s.cast_enabled) {
            return;
        }
        let mut search = lock(&self.search);
        let now = Instant::now();
        let stale = search
            .refreshed
            .is_none_or(|at| at.elapsed() >= REFRESH_EVERY);
        match &search.discovery {
            Some(discovery) if stale => discovery.refresh(),
            Some(_) => return,
            None => {
                let discovery = Discovery::start();
                let changes = discovery.changes();
                let this = self.this.clone();
                std::thread::Builder::new()
                    .name("cast-found".into())
                    .spawn(move || {
                        while changes.recv().is_ok() {
                            let Some(casting) = this.upgrade() else { break };
                            let mut search = lock(&casting.search);
                            let Some(discovery) = &search.discovery else {
                                break;
                            };
                            search.found = discovery.receivers();
                            drop(search);
                            events::changed("cast");
                        }
                    })
                    .ok();
                search.discovery = Some(discovery);
            }
        }
        search.refreshed = Some(now);
        search.looking_until = Some(now + SEARCH);
        drop(search);
        self.protect();
    }

    pub fn end_search(&self) {
        let discovery = lock(&self.search).discovery.take();
        // Its threads are joined, which can take a moment.
        crate::network::aside(move || {
            drop(discovery);
            cast::rest_airplay_remote();
        });
    }

    /// The device that plays is never checked on, which might disturb it.
    fn protect(&self) {
        let ids = {
            let state = lock(&self.state);
            let used = state.active.iter().chain(&state.connecting);
            used.map(|receiver| receiver.id.clone()).collect()
        };
        if let Some(discovery) = &lock(&self.search).discovery {
            discovery.set_in_use(ids);
        }
    }

    // Moving over.

    fn server(&self) -> Result<Arc<MediaServer>, String> {
        let mut server = lock(&self.server);
        if let Some(server) = &*server {
            return Ok(Arc::clone(server));
        }
        let started = MediaServer::start().map_err(|e| e.to_string())?;
        *server = Some(Arc::clone(&started));
        Ok(started)
    }

    /// Connect to a device that was found. The news say `connected` when it is there.
    pub fn connect(&self, id: &str, phone_volume: f32) -> Result<(), String> {
        if !self.settings.with(|s| s.cast_enabled) {
            return Ok(());
        }
        let receiver = {
            let search = lock(&self.search);
            search.found.iter().find(|r| r.id == id).cloned()
        };
        let receiver = receiver.ok_or_else(|| cast_strings().none_found.to_string())?;
        self.open(receiver, phone_volume)
    }

    pub(crate) fn open(&self, receiver: Receiver, phone_volume: f32) -> Result<(), String> {
        {
            let mut state = lock(&self.state);
            let same =
                |other: &Option<Receiver>| other.as_ref().is_some_and(|r| r.id == receiver.id);
            if same(&state.active) || same(&state.connecting) {
                return Ok(());
            }
            state.connecting = Some(receiver.clone());
        }
        self.protect();
        events::changed("cast");
        let volume = self
            .settings
            .with(|s| s.cast_device_volume)
            .then(|| phone_volume.min(START_VOLUME));
        let this = self.this.clone();
        crate::network::aside(move || {
            let Some(casting) = this.upgrade() else {
                return;
            };
            let connected = match receiver.airplay_device() {
                Some(device) => {
                    let gain = if volume.is_some() { 1. } else { phone_volume };
                    AirPlayOutput::connect(device.clone(), volume, gain).map(Connected::Speaker)
                }
                None => casting
                    .server()
                    .and_then(|server| cast::connect(&receiver, server))
                    .map(Connected::Renderer)
                    .map_err(ConnectError::Failed),
            };
            casting.connected(receiver, connected, volume.or(Some(phone_volume)));
        });
        Ok(())
    }

    fn connected(
        &self,
        receiver: Receiver,
        connected: Result<Connected, ConnectError>,
        volume: Option<f32>,
    ) {
        {
            let mut state = lock(&self.state);
            if state.connecting.as_ref().map(|r| &r.id) != Some(&receiver.id) {
                return; // Another one was chosen meanwhile, or none.
            }
            match connected {
                Ok(connected) => {
                    let volume = volume.filter(|_| matches!(connected, Connected::Speaker(_)));
                    state.ready = Some((receiver, connected, volume));
                    drop(state);
                    return self.tell(json!({ "news": "connected" }));
                }
                Err(error) => {
                    state.connecting = None;
                    log::warn!("cannot cast to {}: {error}", receiver.name);
                    events::say(&match error {
                        ConnectError::Unreached => unreached(&receiver.name),
                        ConnectError::Failed(why) => {
                            cast_strings().connect_failed(&receiver.name, &why)
                        }
                    });
                }
            }
        }
        self.protect();
        events::changed("cast");
    }

    /// Playback thread, with everything stopped: play on the device that is ready. `false`
    /// if there is none any more.
    pub fn take(&self) -> bool {
        let Some((receiver, connected, volume)) = lock(&self.state).ready.take() else {
            return false;
        };
        self.let_go();
        let turn = {
            let mut state = lock(&self.state);
            state.turn += 1;
            state.connecting = None;
            state.active = Some(receiver);
            state.volume = volume;
            state.turn
        };
        lock(&self.news).clear();
        let target = match connected {
            Connected::Speaker(output) => {
                self.player.want_rate(Some(AIRPLAY_RATE));
                self.follow_speaker(turn, &output);
                Target::Speaker(Arc::new(Speaker::new(output)))
            }
            Connected::Renderer(session) => {
                let renderer = Arc::new(Renderer {
                    session: Arc::new(session),
                    loads: Arc::default(),
                    clock: Mutex::new(Clock::new(0, false)),
                    loaded: AtomicBool::new(false),
                });
                self.follow_renderer(turn, &renderer);
                Target::Renderer(renderer)
            }
        };
        *lock(&self.target) = target;
        self.protect();
        events::changed("cast");
        true
    }

    /// Playback thread: back to the phone.
    pub fn leave(&self) {
        {
            let mut state = lock(&self.state);
            state.turn += 1;
            state.connecting = None;
            state.ready = None;
            state.active = None;
            state.volume = None;
        }
        lock(&self.news).clear();
        self.let_go();
        self.protect();
        events::changed("cast");
    }

    fn let_go(&self) {
        self.player.want_rate(None);
        let old = std::mem::replace(&mut *lock(&self.target), Target::Phone);
        if matches!(old, Target::Phone) {
            return;
        }
        // Saying goodbye takes seconds if the device is gone.
        crate::network::aside(move || {
            match old {
                Target::Phone => {}
                Target::Speaker(speaker) => speaker.output.close(),
                Target::Renderer(renderer) => {
                    renderer.loads.fetch_add(1, Ordering::AcqRel);
                    renderer.session.close(Duration::from_secs(2));
                }
            }
            cast::rest_airplay_remote();
        });
    }

    /// Casting was switched off in the settings; Java has left the device already.
    pub fn close(&self) {
        self.end_search();
        lock(&self.search).found.clear();
        lock(&self.server).take();
    }

    fn is_turn(&self, turn: u64) -> bool {
        lock(&self.state).turn == turn
    }

    /// The device is gone. Java leaves it when it reads this.
    fn lost(&self, turn: u64, reached: bool, why: &str) {
        let name = {
            let state = lock(&self.state);
            if state.turn != turn {
                return;
            }
            state.active.as_ref().map(|receiver| receiver.name.clone())
        };
        let name = name.unwrap_or_default();
        log::warn!("lost {name}: {why}");
        let text = if reached {
            i18n::phone_text("cast_lost_t", &[&name])
        } else {
            unreached(&name)
        };
        self.tell(json!({ "news": "lost", "text": text }));
    }

    fn follow_speaker(&self, turn: u64, output: &Arc<AirPlayOutput>) {
        enum Heard {
            Lost(String),
            Unreached,
            Command(RemoteCommand),
        }
        let (lost, unreached, commands) = (output.lost(), output.unreached(), output.commands());
        let this = self.this.clone();
        let watch = move || {
            loop {
                let heard = flume::Selector::new()
                    .recv(&lost, |lost| lost.map(Heard::Lost))
                    .recv(&unreached, |it| it.map(|()| Heard::Unreached))
                    .recv(&commands, |command| command.map(Heard::Command))
                    .wait();
                let (Ok(heard), Some(casting)) = (heard, this.upgrade()) else {
                    return;
                };
                if !casting.is_turn(turn) {
                    return;
                }
                match heard {
                    Heard::Lost(why) => return casting.lost(turn, true, &why),
                    Heard::Unreached => {
                        return casting.lost(turn, false, "it never connected back");
                    }
                    Heard::Command(command) => {
                        let button = match command {
                            RemoteCommand::Play => "play",
                            RemoteCommand::Pause => "pause",
                            RemoteCommand::PlayPause => "toggle",
                            RemoteCommand::Next => "next",
                            RemoteCommand::Previous => "previous",
                        };
                        casting.tell(json!({ "news": "button", "button": button }));
                    }
                }
            }
        };
        let thread = std::thread::Builder::new().name("cast-speaker".into());
        if let Err(error) = thread.spawn(watch) {
            log::error!("nobody watches the speaker: {error}");
        }
    }

    fn follow_renderer(&self, turn: u64, renderer: &Arc<Renderer>) {
        let events = renderer.session.events();
        let renderer = Arc::downgrade(renderer);
        let this = self.this.clone();
        let watch = move || {
            while let Ok(event) = events.recv() {
                let (Some(casting), Some(renderer)) = (this.upgrade(), renderer.upgrade()) else {
                    return;
                };
                if !casting.is_turn(turn) || !casting.report(turn, &renderer, event) {
                    return;
                }
            }
        };
        let thread = std::thread::Builder::new().name("cast-renderer".into());
        if let Err(error) = thread.spawn(watch) {
            log::error!("nobody watches the renderer: {error}");
        }
    }

    /// `false` once nothing more is to be expected.
    fn report(&self, turn: u64, renderer: &Renderer, event: SessionEvent) -> bool {
        let set = |ms: Option<u64>, running: bool| {
            let mut clock = lock(&renderer.clock);
            *clock = Clock::new(ms.unwrap_or_else(|| clock.now()), running);
        };
        let running = lock(&renderer.clock).running;
        match event {
            SessionEvent::Loaded {
                sample_rate,
                bit_depth,
                ..
            } => {
                renderer.loaded.store(true, Ordering::Release);
                self.player.presented(SourceFormat {
                    sample_rate,
                    bit_depth,
                    ..SourceFormat::default()
                });
                self.tell(json!({ "news": "moved" }));
            }
            SessionEvent::Playing => {
                set(None, true);
                self.tell(json!({ "news": "playing" }));
            }
            SessionEvent::Paused => {
                set(None, false);
                self.tell(json!({ "news": "paused" }));
            }
            SessionEvent::Buffering(on) => {
                set(None, running && !on);
                self.tell(json!({ "news": "buffering", "on": on }));
            }
            SessionEvent::Position(position) => {
                let ms = position.as_millis() as u64;
                let moved = lock(&renderer.clock).now().abs_diff(ms) > JUMP_MS;
                set(Some(ms), running);
                if moved {
                    self.tell(json!({ "news": "moved" }));
                }
            }
            SessionEvent::Ended => {
                set(None, false);
                self.tell(json!({ "news": "ended" }));
            }
            SessionEvent::Failed(why) => {
                set(None, false);
                self.tell(json!({ "news": "failed", "text": why }));
            }
            SessionEvent::Volume(volume) => {
                lock(&self.state).volume = Some(volume);
                self.tell(json!({ "news": "volume" }));
            }
            SessionEvent::NeverFetched => {
                self.lost(turn, false, "it never fetched the track");
                return false;
            }
            SessionEvent::Lost(why) => {
                self.lost(turn, true, &why);
                return false;
            }
        }
        true
    }

    // Playing.

    pub fn speaker(&self) -> Option<Arc<Speaker>> {
        match self.target() {
            Target::Speaker(speaker) => Some(speaker),
            Target::Phone | Target::Renderer(_) => None,
        }
    }

    /// The playback head of the device: frames for a speaker, milliseconds for a renderer.
    pub fn head(&self) -> u64 {
        match self.target() {
            Target::Phone => 0,
            Target::Speaker(speaker) => speaker.head(),
            Target::Renderer(renderer) => lock(&renderer.clock).now(),
        }
    }

    pub fn order(&self, order: Order) {
        match (self.target(), order) {
            (Target::Phone, _) | (Target::Renderer(_), Order::Rest) => return,
            (Target::Speaker(speaker), Order::Play) => speaker.play(),
            (Target::Speaker(speaker), Order::Pause) => speaker.pause(),
            (Target::Speaker(speaker), Order::Flush) => speaker.flush(),
            (Target::Speaker(speaker), Order::Rest) => {
                speaker.output.suspend();
                cast::rest_airplay_remote();
                return;
            }
            (Target::Renderer(renderer), Order::Play) => renderer.session.play(),
            (Target::Renderer(renderer), Order::Pause) => renderer.session.pause(),
            (Target::Renderer(renderer), Order::Flush) => {
                renderer.loads.fetch_add(1, Ordering::AcqRel);
                renderer.loaded.store(false, Ordering::Release);
                *lock(&renderer.clock) = Clock::new(0, false);
                renderer.session.stop();
            }
        }
        self.progress();
    }

    /// Give a renderer the queue's current track. `false` if there is none.
    pub fn load(&self, at_ms: u64, playing: bool) -> bool {
        let Target::Renderer(renderer) = self.target() else {
            return false;
        };
        if !self.player.present(SourceFormat::default()) {
            return false;
        }
        let Some(entry) = self.player.queue().current() else {
            return false;
        };
        let load = renderer.loads.fetch_add(1, Ordering::AcqRel) + 1;
        renderer.loaded.store(false, Ordering::Release);
        *lock(&renderer.clock) = Clock::new(at_ms, false);
        let Some(listed) = self.library.find(entry.track) else {
            self.tell(json!({ "news": "failed", "text": i18n::strings().unknown.to_string() }));
            return true;
        };
        let (library, news) = (Arc::clone(&self.library), self.this.clone());
        crate::network::aside(move || {
            let abandoned = || renderer.loads.load(Ordering::Acquire) != load;
            let backend: Arc<dyn StreamBackend> = library.clone();
            let shown = |track: &CastTrack| Shown {
                artist: Some(listed.artists.clone()).filter(|artist| !artist.is_empty()),
                album: Some(listed.album.clone()).filter(|album| !album.is_empty()),
                cover: track.cover_art_id.and_then(|id| library.cover(id, true)),
            };
            let track = CastTrack::from(&listed.track);
            let media = cast_media::resolve(&backend, &track, shown, &abandoned);
            if abandoned() {
                return;
            }
            match media {
                Ok(media) => renderer.session.load(cast::Load {
                    media,
                    start: Duration::from_millis(at_ms),
                    autoplay: playing,
                }),
                Err(why) => {
                    if let Some(casting) = news.upgrade() {
                        casting.tell(json!({ "news": "failed", "text": why }));
                    }
                }
            }
        });
        true
    }

    /// Move within the track a renderer has. `false` if it has none, or is no renderer.
    pub fn seek(&self, ms: u64) -> bool {
        let Target::Renderer(renderer) = self.target() else {
            return false;
        };
        if !renderer.loaded.load(Ordering::Acquire) {
            return false;
        }
        let running = lock(&renderer.clock).running;
        *lock(&renderer.clock) = Clock::new(ms, running);
        renderer.session.seek(Duration::from_millis(ms));
        true
    }

    // What a speaker shows.

    /// Another track is heard, or the same from another place.
    pub fn announce(&self) {
        let Target::Speaker(speaker) = self.target() else {
            return;
        };
        self.progress();
        let Some(entry) = self.player.queue().current() else {
            return;
        };
        let turn = {
            let mut shown = lock(&self.shown);
            *shown += 1;
            *shown
        };
        let (library, shown) = (Arc::clone(&self.library), Arc::clone(&self.shown));
        crate::network::aside(move || {
            let Some(listed) = library.find(entry.track) else {
                return;
            };
            let info = cast::TrackInfo {
                title: listed.track.title,
                artist: Some(listed.artists).filter(|artist| !artist.is_empty()),
                album: Some(listed.album).filter(|album| !album.is_empty()),
            };
            let cover = listed.track.cover_art_id;
            let cover = cover.and_then(|id| library.cover(id, true));
            let newest = lock(&shown);
            if *newest == turn {
                let cover = cover.map(cast_media::cover);
                speaker.output.set_now_playing(info, cover);
            }
        });
    }

    fn progress(&self) {
        let Target::Speaker(speaker) = self.target() else {
            return;
        };
        let head = speaker.head();
        let Some(now) = self.player.now(head) else {
            return;
        };
        let length = crate::player::Tracks::length_ms(&*self.library, now.entry.track);
        speaker.output.set_progress(now.position_ms as i64, length);
    }

    // The volume.

    /// The device's volume from 0 to 1, or none if it cannot be set from here.
    pub fn volume(&self) -> Option<f32> {
        let volume = lock(&self.state).volume;
        let ours = self.settings.with(|s| s.cast_device_volume);
        match self.target() {
            Target::Phone => None,
            Target::Speaker(_) => volume,
            // It fetches the file itself, so there is nothing here to make quieter.
            Target::Renderer(_) => volume.filter(|_| ours),
        }
    }

    pub fn set_volume(&self, volume: f32) {
        if self.volume().is_none() && !matches!(self.target(), Target::Renderer(_)) {
            return;
        }
        let volume = volume.clamp(0., 1.);
        let ours = self.settings.with(|s| s.cast_device_volume);
        match self.target() {
            Target::Phone => return,
            Target::Speaker(speaker) if ours => speaker.output.set_device_volume(volume),
            Target::Speaker(speaker) => speaker.output.set_gain(volume),
            Target::Renderer(renderer) if ours => renderer.session.set_volume(volume),
            Target::Renderer(_) => return,
        }
        lock(&self.state).volume = Some(volume);
        events::changed("volume");
    }

    /// For the end of the sleep timer; a renderer plays the file as it is.
    pub fn fade(&self, factor: f32) {
        if let Target::Speaker(speaker) = self.target() {
            let ours = self.settings.with(|s| s.cast_device_volume);
            let volume = if ours {
                1.
            } else {
                lock(&self.state).volume.unwrap_or(1.)
            };
            speaker.output.set_gain(volume * factor);
        }
    }

    /// The setting for whose volume it is was changed.
    pub fn apply_volume_mode(&self) {
        if let Target::Speaker(speaker) = self.target() {
            let ours = self.settings.with(|s| s.cast_device_volume);
            let volume = lock(&self.state).volume.unwrap_or(START_VOLUME);
            if ours {
                let volume = volume.min(START_VOLUME);
                speaker.output.set_gain(1.);
                speaker.output.set_device_volume(volume);
                lock(&self.state).volume = Some(volume);
            } else {
                speaker.output.leave_device_volume();
                speaker.output.set_gain(volume);
            }
        }
        events::changed("volume");
    }

    /// Everything the picker and the player show.
    pub fn describe(&self) -> Value {
        let (found, looking) = {
            let search = lock(&self.search);
            let looking = search
                .looking_until
                .is_some_and(|until| until > Instant::now());
            (search.found.clone(), looking && search.discovery.is_some())
        };
        let state = lock(&self.state);
        let (active, connecting) = (state.active.clone(), state.connecting.clone());
        drop(state);
        let id = |receiver: &Option<Receiver>| receiver.as_ref().map(|r| r.id.clone());
        // One that plays stays in the list, also when nobody looked for it lately.
        let mut found = found;
        if let Some(active) = &active
            && !found.iter().any(|receiver| receiver.id == active.id)
        {
            found.insert(0, active.clone());
        }
        json!({
            "enabled": self.settings.with(|s| s.cast_enabled),
            "looking": looking,
            "found": found.iter().map(describe).collect::<Vec<_>>(),
            "connecting": id(&connecting),
            "active": id(&active),
            "name": active.as_ref().map(|receiver| receiver.name.clone()),
            "renders": matches!(self.target(), Target::Renderer(_)),
            "volume": self.volume(),
        })
    }
}

fn unreached(name: &str) -> String {
    i18n::phone_text("cast_unreached_t", &[name])
}
