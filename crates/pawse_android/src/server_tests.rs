//! The app against a media server: a small one with the Subsonic calls the app makes, which
//! can lose its connection at any byte.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use music_library::LibraryRepository;
use serde_json::{Value, json};

use crate::commands::tests::Phone;
use crate::library::View;
use crate::network::{Condition, Link};
use crate::player::{Rendered, Started};
use crate::stream::tests::write_ramp;

const RATE: u32 = 48_000;
const FRAMES: u32 = RATE * 6;
const PASSWORD: &str = "correct horse";

struct Server {
    url: String,
    down: AtomicBool,
    /// Files break off at this byte.
    until: AtomicU64,
    files: Vec<Vec<u8>>,
}

impl Server {
    fn start(files: Vec<Vec<u8>>) -> Arc<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let server = Arc::new(Self {
            url: format!("http://{}", listener.local_addr().unwrap()),
            down: AtomicBool::new(false),
            until: AtomicU64::new(u64::MAX),
            files,
        });
        let own = Arc::clone(&server);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let own = Arc::clone(&own);
                std::thread::spawn(move || own.serve(stream));
            }
        });
        server
    }

    fn serve(&self, stream: TcpStream) {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut out = stream;
        loop {
            let (mut first, mut range) = (String::new(), None);
            if reader.read_line(&mut first).unwrap_or(0) == 0 {
                return;
            }
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) < 3 {
                    break;
                }
                let line = line.to_ascii_lowercase();
                if let Some(from) = line.strip_prefix("range: bytes=") {
                    range = from.split('-').next().unwrap().trim().parse::<usize>().ok();
                }
            }
            if self.down.load(Ordering::SeqCst) {
                return;
            }
            let target = first.split(' ').nth(1).unwrap();
            let (path, query) = target.split_once('?').unwrap_or((target, ""));
            let param = |name: &str| {
                let mut all = query.split('&').filter_map(|pair| pair.split_once('='));
                all.find(|(key, _)| *key == name).map(|(_, value)| value)
            };
            let method = path.rsplit('/').next().unwrap().trim_end_matches(".view");
            if method == "download" {
                let at: usize = param("id")
                    .unwrap()
                    .trim_start_matches('s')
                    .parse()
                    .unwrap();
                if !self.send_file(&mut out, &self.files[at], range) {
                    return;
                }
                continue;
            }
            let good = param("p") == Some(&format!("enc:{}", hex(PASSWORD)))
                || param("t").is_some_and(|t| {
                    // The salted form is checked by the client crate's own tests.
                    !t.is_empty() && param("u") == Some("me")
                });
            let answer = if good {
                self.answer(method, param("songOffset").unwrap_or("0"))
            } else {
                json!({ "status": "failed", "error": { "code": 40, "message": "no" } })
            };
            let body = json!({ "subsonic-response": answer }).to_string();
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
                body.len()
            );
            if out.write_all((head + &body).as_bytes()).is_err() {
                return;
            }
        }
    }

    fn answer(&self, method: &str, offset: &str) -> Value {
        let songs: Vec<Value> = (0..self.files.len())
            .filter(|_| offset == "0")
            .map(|at| {
                json!({
                    "id": format!("s{at}"), "title": format!("Song {at}"),
                    "album": "Far Away", "albumId": "a", "artist": "Somebody",
                    "track": at + 1, "duration": FRAMES / RATE, "suffix": "wav",
                    "size": self.files[at].len(), "isDir": false, "path": format!("{at}.wav"),
                })
            })
            .collect();
        let mut answer = json!({ "status": "ok", "version": "1.16.1" });
        match method {
            "search3" => answer["searchResult3"] = json!({ "song": songs }),
            "getAlbumList2" => {
                let albums = if offset == "0" {
                    json!([{ "id": "a" }])
                } else {
                    json!([])
                };
                answer["albumList2"] = json!({ "album": albums });
            }
            "getAlbum" => answer["album"] = json!({ "id": "a", "song": songs }),
            "getStarred2" => answer["starred2"] = json!({ "song": songs[1..] }),
            "getLyricsBySongId" => {
                let line = json!([{ "start": 0, "value": "from the server" }]);
                let lyrics = json!([{ "synced": true, "line": line }]);
                answer["lyricsList"] = json!({ "structuredLyrics": lyrics });
            }
            _ => {}
        }
        answer
    }

    /// `false` when the connection broke.
    fn send_file(&self, out: &mut TcpStream, file: &[u8], range: Option<usize>) -> bool {
        let start = range.unwrap_or(0);
        let head = format!(
            "HTTP/1.1 206 Partial Content\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\n\
             Content-Range: bytes {start}-{}/{}\r\n\r\n",
            file.len() - start,
            file.len() - 1,
            file.len()
        );
        if out.write_all(head.as_bytes()).is_err() {
            return false;
        }
        let mut at = start;
        for chunk in file[start..].chunks(16 * 1024) {
            let until = self.until.load(Ordering::SeqCst);
            if self.down.load(Ordering::SeqCst) || at as u64 >= until {
                return false;
            }
            if out.write_all(chunk).is_err() {
                return false;
            }
            at += chunk.len();
        }
        true
    }
}

fn hex(text: &str) -> String {
    text.bytes().map(|byte| format!("{byte:02x}")).collect()
}

fn wait_for(what: &str, mut there: impl FnMut() -> bool) {
    let began = Instant::now();
    while !there() {
        assert!(began.elapsed() < Duration::from_secs(20), "no {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A phone that has added a server with `count` songs, which play on into each other.
fn connected(name: &str, count: u32) -> (Phone, Arc<Server>, Vec<i64>) {
    let phone = Phone::new(name, &["own.wav"]);
    let files = (0..count)
        .map(|at| {
            let path = phone.root.join(format!("server-{at}.wav"));
            write_ramp(&path, RATE, (at * FRAMES) as i16, FRAMES as usize);
            std::fs::read(path).unwrap()
        })
        .collect();
    let server = Server::start(files);
    assert!(!phone.app.network.unlock());
    let login = json!({ "url": server.url, "username": "me", "password": PASSWORD });
    let key = phone.done("servers.add_subsonic", login);
    let key = key.as_str().unwrap().to_string();
    let network = &phone.app.network;
    let repo = phone.app.library.repo();
    wait_for("tracks", || {
        network.condition(&key) == Condition::Fine
            && !network.sync.syncing().contains(&key)
            && repo.all_tracks().unwrap().len() == count as usize + 1
    });
    let songs = phone.rows(&View::Tracks);
    let songs = songs.iter().filter(|row| row.title.starts_with("Song"));
    let songs = songs.map(|row| row.id).collect();
    (phone, server, songs)
}

fn sample(at: u32) -> i32 {
    i32::from(at as i16)
}

/// Play to the end, waiting where the player waits. `meanwhile` sees every wait.
fn listen(phone: &Phone, mut meanwhile: impl FnMut()) -> (Vec<i32>, Rendered) {
    let player = &phone.app.player;
    let (mut heard, mut buffer) = (Vec::new(), vec![0f32; 8_192]);
    let began = Instant::now();
    loop {
        assert!(began.elapsed() < Duration::from_secs(40), "stuck");
        match player.render(&mut buffer) {
            Rendered::Frames(frames) => {
                let left = buffer[..frames * 2].iter().step_by(2);
                heard.extend(left.map(|s| (s * 32768.0) as i32));
            }
            Rendered::Waiting => {
                meanwhile();
                std::thread::sleep(Duration::from_millis(5));
            }
            other => return (heard, other),
        }
    }
}

fn begin(phone: &Phone, at_ms: u64) -> Started {
    let player = &phone.app.player;
    let mut started = player.start(at_ms);
    wait_for("start", || {
        if started == Started::Waiting {
            started = player.arrive();
        }
        started != Started::Waiting
    });
    started
}

fn queue(phone: &Phone, songs: &[i64]) {
    let source = Default::default();
    phone.app.player.queue().replace(songs, 0, false, source);
}

#[test]
fn a_server_is_added_listed_and_its_password_sealed() {
    let (phone, server, songs) = connected("server-add", 2);
    assert_eq!(songs.len(), 2);
    let list = phone.done("servers.list", json!({}));
    let row = &list["servers"][0];
    assert_eq!(
        (&row["state"], &row["kind"]),
        (&json!("fine"), &json!("subsonic"))
    );
    assert_eq!(row["open_text"], true, "http is not encrypted");
    let kept = std::fs::read_to_string(phone.root.join("private/accounts.json")).unwrap();
    assert!(kept.contains(&server.url) && !kept.contains(PASSWORD));

    let wrong = json!({ "url": server.url, "username": "you", "password": "x" });
    let refused = phone.call("servers.add_subsonic", wrong);
    assert_eq!(refused["error"], "Wrong username or password");

    phone.done("servers.remove", json!({ "server": row["key"] }));
    assert_eq!(
        phone.rows(&View::Tracks).len(),
        1,
        "only the phone's own file is left"
    );
}

#[test]
fn an_album_from_a_server_plays_without_a_gap_and_stays() {
    let (phone, server, songs) = connected("server-play", 2);
    queue(&phone, &songs);
    assert_eq!(begin(&phone, 0), Started::Rate(RATE));
    assert!(phone.app.player.now(0).is_some());
    let (heard, end) = listen(&phone, || {});
    assert_eq!(end, Rendered::End);
    let expected: Vec<i32> = (0..FRAMES * 2).map(sample).collect();
    assert!(heard == expected, "{} frames", heard.len());

    // Both are kept, so the server is no longer needed, nor is a network.
    server.down.store(true, Ordering::SeqCst);
    phone.app.network.set_link(Link::None);
    assert_eq!(begin(&phone, 3_000), Started::Rate(RATE));
    let (heard, _) = listen(&phone, || {});
    assert!(
        heard == expected[RATE as usize * 3..],
        "{} frames",
        heard.len()
    );
    assert!(!phone.app.player.is_streaming());
}

#[test]
fn a_server_that_goes_away_for_a_while_costs_no_note() {
    let (phone, server, songs) = connected("server-lost", 1);
    let half = server.files[0].len() as u64 / 2;
    server.until.store(half, Ordering::SeqCst);
    queue(&phone, &songs);
    assert_eq!(begin(&phone, 0), Started::Rate(RATE));
    let mut waits = 0;
    let (heard, end) = listen(&phone, || {
        waits += 1;
        if waits == 20 {
            server.until.store(u64::MAX, Ordering::SeqCst);
            phone.app.player.nudge();
        }
    });
    assert_eq!(end, Rendered::End);
    assert!(waits > 0, "nothing was missing");
    let expected: Vec<i32> = (0..FRAMES).map(sample).collect();
    assert!(heard == expected, "{} frames", heard.len());
}

#[test]
fn without_a_network_a_track_that_is_not_kept_fails_at_once() {
    let (phone, server, songs) = connected("server-offline", 1);
    server.down.store(true, Ordering::SeqCst);
    phone.app.network.set_link(Link::None);
    queue(&phone, &songs);
    let began = Instant::now();
    assert_eq!(begin(&phone, 1_000), Started::Broken);
    assert!(began.elapsed() < Duration::from_secs(5));
    assert!(phone.app.player.take_error().is_some());
    phone.app.player.give_up(1_000);
    assert_eq!(phone.app.player.now(0).unwrap().position_ms, 1_000);

    server.down.store(false, Ordering::SeqCst);
    phone.app.network.set_link(Link::Free);
    assert_eq!(begin(&phone, 1_000), Started::Rate(RATE));
}

#[test]
fn an_album_is_saved_to_the_cache_and_moved_to_the_phone() {
    let (phone, _server, songs) = connected("server-move", 2);
    let album = phone.app.library.find(songs[0]).unwrap().track.album_id;
    let what = json!({ "kind": "album", "id": album });
    let before = phone.done("cache.state", what.clone());
    assert_eq!(
        (&before["remote"], &before["missing"]),
        (&json!(true), &json!(true))
    );
    phone.done("cache.fill", what.clone());
    wait_for("cache", || {
        phone.done("cache.state", what.clone())["running"].is_null()
    });
    assert_eq!(phone.done("cache.state", what)["missing"], false);

    let folder = phone.root.join("Music");
    phone.done("album.move", json!({ "album": album, "folder": folder }));
    wait_for("files", || {
        phone.done("album.state", json!({ "album": album }))["running"].is_null()
    });
    let placed = folder.join("Somebody/Far Away/01 - Song 0.wav");
    assert!(placed.exists(), "{}", placed.display());

    // Where no picture may be put next to it, the file itself takes the cover.
    let mut cover = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(8, 8)
        .write_to(&mut cover, image::ImageFormat::Png)
        .unwrap();
    let title = |file| music_indexer::metadata::read_metadata(file).unwrap().title;
    let before = title(&placed);
    tag_writer::write_cover(&placed, cover.get_ref()).unwrap();
    assert_eq!(
        music_indexer::metadata::extract_embedded_cover(&placed).as_ref(),
        Some(cover.get_ref())
    );
    assert_eq!(title(&placed), before);
}

#[test]
fn stars_and_lyrics_come_from_the_server() {
    let (phone, _server, songs) = connected("server-stars", 2);
    let key = phone.app.network.servers()[0].key();
    phone.done("sync.stars", json!({ "server": key }));
    let repo = phone.app.library.repo();
    wait_for("stars", || repo.liked_tracks().unwrap().len() == 1);

    phone.app.settings.set("lyrics_from_internet", json!(false));
    let ask = json!({ "track": songs[0], "fresh": true, "auto": true });
    let first = phone.done("lyrics", ask);
    assert_eq!(
        (&first["searching"], &first["can_search"]),
        (&json!(true), &json!(false))
    );
    let ask = json!({ "track": songs[0], "auto": true });
    wait_for("lyrics", || {
        phone.done("lyrics", ask.clone())["source"] == "server"
    });
}
