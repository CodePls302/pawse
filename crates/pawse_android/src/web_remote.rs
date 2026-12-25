//! The desktop's web remote on a phone: a page in the local network that shows what plays and
//! controls it.
//!
//! The server listens only on the addresses `WebRemote.java` names, those of Wi-Fi and cable,
//! never on that of the mobile network. Like the desktop's it asks for no password.
//!
//! What a browser wants comes in on a thread of the server. Playback belongs to the player's
//! thread on the Java side, so a wish is only noted here, and [`events::remote`] says so.

use std::collections::VecDeque;
use std::hash::{BuildHasher, RandomState};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use app_core::queue::{QueueSource, RepeatMode};
use i18n::strings;
use library_access::{AccessPrefs, LibraryAccess, artist_display_tracks};
use music_library::{LibraryRepository, Track};
use pawse_remote::{Command, PlayerState, QueueItem, RemoteServer, StateHandle, StateRx};
use serde_json::{Value, json};

use crate::app::lock;
use crate::commands::{Answer, Args};
use crate::events;
use crate::library::Library;
use crate::network::Network;
use crate::player::Player;
use crate::prefs::Store;
use crate::queue::{Entry, Source};

type Items = Arc<Vec<QueueItem>>;

pub struct WebRemote {
    library: Arc<Library>,
    player: Arc<Player>,
    network: Arc<Network>,
    settings: Arc<Store>,
    handle: StateHandle,
    state: StateRx,
    access: Arc<AccessPrefs>,
    serving: Mutex<Serving>,
    wishes: Mutex<VecDeque<Command>>,
    /// The queue as the browser gets it, and what it was made from.
    items: Mutex<Option<((u32, u64), Items)>>,
    seed: RandomState,
    library_revision: AtomicU64,
    lyrics_revision: AtomicU64,
}

#[derive(Default)]
struct Serving {
    servers: Vec<(SocketAddr, RemoteServer)>,
    problem: Option<String>,
}

fn repeat_of(mode: RepeatMode) -> pawse_remote::RepeatMode {
    match mode {
        RepeatMode::Off => pawse_remote::RepeatMode::Off,
        RepeatMode::All => pawse_remote::RepeatMode::All,
        RepeatMode::One => pawse_remote::RepeatMode::One,
        RepeatMode::StopAfterTrack => pawse_remote::RepeatMode::StopAfterTrack,
    }
}

fn repeat_from(mode: pawse_remote::RepeatMode) -> RepeatMode {
    match mode {
        pawse_remote::RepeatMode::Off => RepeatMode::Off,
        pawse_remote::RepeatMode::All => RepeatMode::All,
        pawse_remote::RepeatMode::One => RepeatMode::One,
        pawse_remote::RepeatMode::StopAfterTrack => RepeatMode::StopAfterTrack,
    }
}

/// What a wish means for playback.
#[derive(Debug, Default, PartialEq, Eq)]
struct Effect {
    /// Another track is the current one.
    restart: bool,
    play: bool,
}

impl WebRemote {
    pub fn new(
        library: Arc<Library>,
        player: Arc<Player>,
        network: Arc<Network>,
        settings: Arc<Store>,
    ) -> Self {
        let (handle, state) = pawse_remote::channel();
        Self {
            library,
            player,
            network,
            settings,
            handle,
            state,
            access: Arc::default(),
            serving: Mutex::default(),
            wishes: Mutex::default(),
            items: Mutex::default(),
            seed: RandomState::new(),
            library_revision: AtomicU64::new(0),
            lyrics_revision: AtomicU64::new(0),
        }
    }

    pub fn run(&'static self, action: &str, args: &Args) -> Answer {
        match action {
            "serve" => Ok(self.serve(&args.texts("addresses"))),
            "publish" => {
                self.publish(args);
                Ok(Value::Null)
            }
            "wish" => {
                let effect = self.grant()?;
                Ok(json!({ "restart": effect.restart, "play": effect.play }))
            }
            _ => Err(format!("no such command: remote.{action}")),
        }
    }

    /// The settings a browser's view of the library depends on.
    pub fn apply(&self) {
        let (grouping, online, prefer_web) = self.settings.with(|s| {
            let grouping = s.artists_grouping;
            (grouping, s.lyrics_from_internet, s.lyrics_prefer_web)
        });
        self.access.set_grouping(grouping);
        self.access.set_lyrics(online, prefer_web);
    }

    /// Be there under these addresses and no others. Without any, the server is gone.
    fn serve(&'static self, addresses: &[String]) -> Value {
        let port = self.settings.with(|s| s.remote_port);
        let wanted: Vec<SocketAddr> = addresses
            .iter()
            .filter_map(|text| text.parse::<IpAddr>().ok())
            .map(|address| SocketAddr::new(address, port))
            .collect();
        let mut serving = lock(&self.serving);
        // Closing one waits until its port is free.
        serving.servers.retain(|(at, _)| wanted.contains(at));
        serving.problem = None;
        self.apply();
        for at in wanted {
            if serving.servers.iter().any(|(known, _)| *known == at) {
                continue;
            }
            match self.open(at) {
                Ok(server) => serving.servers.push((at, server)),
                Err(error) => {
                    serving.problem = Some(strings().remote_start_failed(port, &error));
                }
            }
        }
        if serving.servers.is_empty() {
            self.handle.publish(PlayerState::idle());
            *lock(&self.items) = None;
        }
        let urls = serving.servers.iter().map(|(at, _)| format!("http://{at}"));
        json!({ "urls": urls.collect::<Vec<_>>(), "problem": serving.problem })
    }

    fn open(&'static self, at: SocketAddr) -> Result<RemoteServer, String> {
        let access = LibraryAccess::new(
            self.library.shared_repo(),
            Arc::clone(&self.access),
            Arc::clone(&self.network.lyrics_gate),
        )
        .with_remote_media(self.network.media.clone());
        let (sink, wishes) = pawse_remote::commands();
        let (server, ready) = pawse_remote::spawn(at, self.state.clone(), sink, Arc::new(access));
        ready
            .blocking_recv()
            .unwrap_or_else(|_| Err("the server is gone".to_string()))?;
        // Ends with the server, which holds the other side.
        std::thread::Builder::new()
            .name("web remote".to_string())
            .spawn(move || {
                for wish in wishes {
                    events::remote(&self.hear(wish));
                }
            })
            .map_err(|error| error.to_string())?;
        Ok(server)
    }

    /// A browser wants something. Says whether that is for [`Self::grant`], or else what the
    /// player has to do.
    fn hear(&self, wish: Command) -> Value {
        match wish {
            Command::PlayPause => json!({ "do": "toggle" }),
            Command::Next => json!({ "do": "next" }),
            Command::Prev => json!({ "do": "previous" }),
            Command::Seek { position_ms } => json!({ "do": "seek", "ms": position_ms }),
            Command::SetVolume { volume } if volume.is_finite() => {
                json!({ "do": "volume", "volume": volume.clamp(0., 1.) })
            }
            Command::Refresh | Command::SetVolume { .. } => json!({ "do": "publish" }),
            Command::FindLyrics { track_id } => {
                let online = self.settings.with(|s| s.lyrics_from_internet);
                let current = self.player.queue().current();
                let is_current = current.is_some_and(|entry| entry.track == track_id);
                // The answer arrives as news about lyrics; without a search that is now.
                if online && is_current && self.network.search_lyrics(track_id) {
                    json!({ "do": "nothing" })
                } else {
                    json!({ "do": "publish", "lyrics": true })
                }
            }
            wish => {
                lock(&self.wishes).push_back(wish);
                json!({ "do": "wish" })
            }
        }
    }

    /// Do to the queue what was asked for first. For the player's thread.
    fn grant(&self) -> Result<Effect, String> {
        let Some(wish) = lock(&self.wishes).pop_front() else {
            return Ok(Effect::default());
        };
        let repo = self.library.repo();
        let grouping = self.settings.with(|s| s.artists_grouping);
        let of_artist = |id: i64, full: bool| artist_display_tracks(repo, id, full, grouping);
        let of_album = |id: i64| repo.tracks_for_album(id).unwrap_or_default();
        let of_playlist = |id: i64| repo.tracks_for_playlist(id).unwrap_or_default();
        let liked = || repo.liked_tracks().unwrap_or_default();
        Ok(match wish {
            Command::PlayAt { index } => {
                let mut queue = self.player.queue();
                let there = index < queue.entries().len();
                Effect {
                    restart: there && queue.select(index),
                    play: there,
                }
            }
            Command::RemoveAt { index } => Effect {
                restart: self.player.queue().remove(index),
                play: false,
            },
            Command::SetShuffle { on } => {
                let repeat = self.player.queue().repeat();
                self.player.set_modes(on, repeat);
                Effect::default()
            }
            Command::SetRepeat { mode } => {
                let shuffled = self.player.queue().is_shuffled();
                self.player.set_modes(shuffled, repeat_from(mode));
                Effect::default()
            }
            Command::PlayArtistTrack {
                artist_id,
                track_id,
                full,
            } => self.play(of_artist(artist_id, full), track_id, Source::default()),
            Command::QueueArtistTrack {
                artist_id,
                track_id,
                full,
            } => self.enqueue(of_artist(artist_id, full), |track| track.id == track_id),
            Command::QueueArtistAlbum {
                artist_id,
                album_id,
                full,
            } => self.enqueue(of_artist(artist_id, full), |track| {
                track.album_id == album_id
            }),
            Command::PlayAlbumTrack { album_id, track_id } => {
                self.play(of_album(album_id), track_id, Source::default())
            }
            Command::QueueAlbumTrack { album_id, track_id } => {
                self.enqueue(of_album(album_id), |track| track.id == track_id)
            }
            Command::QueueAlbum { album_id } => self.enqueue(of_album(album_id), |_| true),
            Command::PlayPlaylistTrack {
                playlist_id,
                track_id,
            } => {
                let playlists = repo.playlists().unwrap_or_default();
                let playlist = playlists.into_iter().find(|p| p.id == playlist_id);
                let source = Source {
                    kind: QueueSource::Playlist(playlist_id),
                    name: playlist.map(|p| p.name).unwrap_or_default(),
                };
                self.play(of_playlist(playlist_id), track_id, source)
            }
            Command::QueuePlaylistTrack {
                playlist_id,
                track_id,
            } => self.enqueue(of_playlist(playlist_id), |track| track.id == track_id),
            Command::QueuePlaylist { playlist_id } => {
                self.enqueue(of_playlist(playlist_id), |_| true)
            }
            Command::PlayLikedTrack { track_id } => self.play(liked(), track_id, Source::default()),
            Command::QueueLikedTrack { track_id } => {
                self.enqueue(liked(), |track| track.id == track_id)
            }
            Command::QueueLiked => self.enqueue(liked(), |_| true),
            // Those were dealt with when they came in.
            Command::PlayPause
            | Command::Next
            | Command::Prev
            | Command::Seek { .. }
            | Command::Refresh
            | Command::SetVolume { .. }
            | Command::FindLyrics { .. } => Effect::default(),
        })
    }

    fn play(&self, tracks: Vec<Track>, track: i64, source: Source) -> Effect {
        let Some(start) = tracks.iter().position(|known| known.id == track) else {
            return Effect::default();
        };
        let ids: Vec<i64> = tracks.iter().map(|track| track.id).collect();
        let mut queue = self.player.queue();
        let shuffled = queue.is_shuffled();
        queue.replace(&ids, start, shuffled, source);
        Effect {
            restart: true,
            play: true,
        }
    }

    fn enqueue(&self, tracks: Vec<Track>, wanted: impl Fn(&Track) -> bool) -> Effect {
        let tracks = tracks.into_iter().filter(|track| wanted(track));
        let ids: Vec<i64> = tracks.map(|track| track.id).collect();
        let unique = self.settings.with(|s| s.queue_deduplication);
        self.player.queue().enqueue(&ids, false, unique);
        Effect::default()
    }

    /// Tell the browsers how things are. The page counts the seconds itself.
    fn publish(&self, args: &Args) {
        if args.on("library") {
            self.library_revision.fetch_add(1, Ordering::Relaxed);
        }
        if args.on("lyrics") {
            self.lyrics_revision.fetch_add(1, Ordering::Relaxed);
        }
        if lock(&self.serving).servers.is_empty() {
            return;
        }
        let (entries, position, revision, shuffle, repeat) = {
            let queue = self.player.queue();
            (
                queue.entries().to_vec(),
                queue.position(),
                queue.revision(),
                queue.is_shuffled(),
                queue.repeat(),
            )
        };
        let library_rev = self.library_revision.load(Ordering::Relaxed);
        let made_from = (revision, library_rev);
        let queue = {
            let mut kept = lock(&self.items);
            match &*kept {
                Some((from, items)) if *from == made_from => Arc::clone(items),
                _ => {
                    let items = Arc::new(self.items_of(&entries));
                    *kept = Some((made_from, Arc::clone(&items)));
                    items
                }
            }
        };
        let milliseconds = |name| args.maybe_id(name).and_then(|ms| u64::try_from(ms).ok());
        let current = entries.get(position).copied();
        let listed = current.and_then(|entry| self.library.find(entry.track));
        let number = |name| args.get(name).and_then(Value::as_f64).unwrap_or(1.) as f32;
        let state = PlayerState {
            has_track: current.is_some(),
            track_id: current.map(|entry| entry.track),
            title: listed.as_ref().map(|listed| listed.track.title.clone()),
            artist: queue.get(position).and_then(|item| item.artist.clone()),
            album: listed.as_ref().map(|listed| listed.album.clone()),
            playing: args.on("playing"),
            buffering: args.on("buffering"),
            position_ms: milliseconds("position").unwrap_or(0),
            duration_ms: milliseconds("duration").unwrap_or(0),
            cover_id: listed.and_then(|listed| listed.track.cover_art_id),
            queue_index: current.map(|_| position),
            queue_rev: self.fingerprint(made_from),
            library_rev,
            lyrics_rev: self.lyrics_revision.load(Ordering::Relaxed),
            shuffle,
            repeat: repeat_of(repeat),
            volume: number("volume"),
            volume_locked: args.on("volume_locked"),
            queue,
            ..PlayerState::idle()
        };
        self.handle.publish(state);
    }

    /// Another one for every queue, even after a restart of the app, that JavaScript can hold.
    fn fingerprint(&self, made_from: (u32, u64)) -> u64 {
        self.seed.hash_one(made_from) >> 11
    }

    fn items_of(&self, entries: &[Entry]) -> Vec<QueueItem> {
        let ids: Vec<i64> = entries.iter().map(|entry| entry.track).collect();
        let artists = self.library.repo().track_artists_map(&ids);
        let artists = artists.unwrap_or_default();
        ids.into_iter()
            .map(|id| {
                let listed = self.library.find(id);
                let first = artists.get(&id).and_then(|names| names.first().cloned());
                QueueItem {
                    id,
                    title: listed.as_ref().map_or_else(
                        || strings().unknown.to_string(),
                        |listed| listed.track.title.clone(),
                    ),
                    artist: first.or_else(|| {
                        let own = listed.as_ref().map(|listed| listed.artists.clone());
                        own.filter(|artists| !artists.is_empty())
                    }),
                    cover_id: listed.and_then(|listed| listed.track.cover_art_id),
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::time::Duration;

    use super::*;
    use crate::commands::tests::Phone;

    fn ask(port: u16, request: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer
    }

    fn get(port: u16, path: &str) -> String {
        ask(
            port,
            &format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"),
        )
    }

    fn post(port: u16, wish: &str) {
        let length = wish.len();
        let answer = ask(
            port,
            &format!(
                "POST /api/command HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\
                 Content-Type: application/json\r\nContent-Length: {length}\r\n\r\n{wish}"
            ),
        );
        assert!(answer.starts_with("HTTP/1.1 202"), "{answer}");
    }

    /// The wish of a browser as it reaches the player.
    fn granted(phone: &Phone) -> Effect {
        for _ in 0..100 {
            if !lock(&phone.app.remote.wishes).is_empty() {
                return phone.app.remote.grant().unwrap();
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("no wish arrived");
    }

    #[test]
    fn a_browser_sees_and_changes_the_queue_while_the_server_is_on() {
        let phone = Phone::new("web-remote", &["a/one.wav", "a/two.wav", "b/three.wav"]);
        let port = TcpListener::bind("127.0.0.1:0")
            .and_then(|listener| listener.local_addr())
            .unwrap()
            .port();
        phone.app.settings.set("remote_port", json!(port)).unwrap();
        let on = phone.done("remote.serve", json!({ "addresses": ["127.0.0.1"] }));
        assert_eq!(
            on,
            json!({ "urls": [format!("http://127.0.0.1:{port}")], "problem": null })
        );
        // Asked again, it goes on serving.
        assert_eq!(
            phone.done("remote.serve", json!({ "addresses": ["127.0.0.1"] })),
            on
        );

        let tracks: Vec<i64> = {
            let all = phone.app.library.repo().all_tracks().unwrap();
            all.iter().map(|track| track.id).collect()
        };
        let mut queue = phone.app.player.queue();
        queue.replace(&tracks, 0, false, Source::default());
        drop(queue);
        phone.done(
            "remote.publish",
            json!({ "position": 1500, "playing": true, "volume": 0.5 }),
        );
        let state = get(port, "/api/state");
        assert!(state.contains("\"position_ms\":1500"), "{state}");
        assert!(state.contains("\"playing\":true"), "{state}");
        let titles = get(port, "/api/queue");
        for title in ["one", "two", "three"] {
            assert!(titles.contains(title), "{titles}");
        }

        post(port, "{\"cmd\":\"play_at\",\"index\":2}");
        let started = Effect {
            restart: true,
            play: true,
        };
        assert_eq!(granted(&phone), started);
        assert_eq!(phone.app.player.queue().position(), 2);
        post(port, "{\"cmd\":\"remove_at\",\"index\":0}");
        assert_eq!(granted(&phone), Effect::default());
        assert_eq!(phone.app.player.queue().entries().len(), 2);
        post(port, "{\"cmd\":\"set_shuffle\",\"on\":true}");
        granted(&phone);
        assert!(phone.app.player.queue().is_shuffled());

        let off = phone.done("remote.serve", json!({ "addresses": [] }));
        assert_eq!(off["urls"], json!([]));
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
    }

    #[test]
    fn a_port_in_use_is_reported() {
        let phone = Phone::new("web-remote-busy", &[]);
        let taken = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = taken.local_addr().unwrap().port();
        phone.app.settings.set("remote_port", json!(port)).unwrap();
        let state = phone.done("remote.serve", json!({ "addresses": ["127.0.0.1"] }));
        assert_eq!(state["urls"], json!([]));
        let problem = state["problem"].as_str().unwrap();
        assert!(problem.contains(&port.to_string()), "{problem}");
    }
}
