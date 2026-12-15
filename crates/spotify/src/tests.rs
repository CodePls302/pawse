use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Mutex;
use std::time::Duration;

use super::auth::{Callback, authorize_url, challenge, parse_callback};
use super::http::{decode, parse_error_message, parse_retry_after};
use super::model::{Image, largest_image, year};
use super::*;

static FIXED_PORT: Mutex<()> = Mutex::new(());

fn page<T: for<'de> serde::Deserialize<'de>>(json: &str) -> Page<T> {
    serde_json::from_str(json).unwrap()
}

const LIKED: &str = r#"{
  "href": "https://api.spotify.com/v1/me/tracks?offset=0&limit=50",
  "next": "https://api.spotify.com/v1/me/tracks?offset=50&limit=50",
  "items": [
    {"added_at": "2026-01-01T00:00:00Z", "track": {
      "id": "4uLU6hMCjMI75M1A2tKUQC", "type": "track", "name": "Never Gonna Give You Up",
      "is_local": false, "duration_ms": 213573, "track_number": 1, "disc_number": 1,
      "artists": [{"id": "0gxyHStUsqpMadRV0Di1Qt", "name": "Rick Astley"}],
      "external_ids": {"isrc": "GBARL9300135"},
      "album": {"id": "6N9PS4QXF1D0OWPk0Sxtb4", "name": "Whenever You Need Somebody",
        "release_date": "1987-11-12", "release_date_precision": "day",
        "artists": [{"name": "Rick Astley"}],
        "images": [
          {"url": "https://i.scdn.co/image/small", "width": 64, "height": 64},
          {"url": "https://i.scdn.co/image/large", "width": 640, "height": 640},
          {"url": "https://i.scdn.co/image/mid", "width": 300, "height": 300}
        ]}}},
    {"added_at": "2026-01-02T00:00:00Z", "track": null},
    null,
    {"track": {"id": null, "name": "My Demo", "is_local": true, "type": "track",
      "artists": [{"name": "Me"}], "album": null, "duration_ms": 1000}},
    {"track": {"id": "2", "name": "No Album", "artists": [{"name": null}, {"name": "B"}],
      "album": null, "duration_ms": "1000", "track_number": null, "external_ids": null}}
  ]
}"#;

#[test]
fn a_liked_songs_page_keeps_real_tracks_and_drops_the_rest() {
    let page: Page<SavedTrack> = page(LIKED);
    assert_eq!(
        page.next.as_deref(),
        Some("https://api.spotify.com/v1/me/tracks?offset=50&limit=50")
    );
    let tracks: Vec<Track> = page
        .items
        .into_iter()
        .filter_map(|saved| saved.track?.into_track(None))
        .collect();
    assert_eq!(tracks.len(), 2);
    assert_eq!(
        tracks[0],
        Track {
            id: "4uLU6hMCjMI75M1A2tKUQC".into(),
            name: "Never Gonna Give You Up".into(),
            artists: vec!["Rick Astley".into()],
            album: Some("Whenever You Need Somebody".into()),
            album_id: Some("6N9PS4QXF1D0OWPk0Sxtb4".into()),
            album_artists: vec!["Rick Astley".into()],
            image_url: Some("https://i.scdn.co/image/large".into()),
            duration_ms: Some(213573),
            track_number: Some(1),
            disc_number: Some(1),
            year: Some(1987),
            isrc: Some("GBARL9300135".into()),
        }
    );
    assert_eq!(
        tracks[1],
        Track {
            id: "2".into(),
            name: "No Album".into(),
            artists: vec!["B".into()],
            duration_ms: Some(1000),
            ..Track::default()
        }
    );
}

const PLAYLIST_ITEMS: &str = r#"{
  "next": null,
  "items": [
    {"is_local": false, "item": {"id": "a", "type": "track", "name": "New Key",
      "artists": [{"name": "X"}], "album": {"name": "AX", "release_date": "2001"}}},
    {"is_local": false, "track": {"id": "b", "type": "track", "name": "Legacy Key",
      "artists": [{"name": "Y"}]}},
    {"is_local": false, "item": null, "track": null},
    null,
    {"is_local": true, "item": {"id": null, "type": "track", "name": "Local File",
      "is_local": true}},
    {"is_local": false, "item": {"id": "ep1", "type": "episode", "name": "A Podcast"}},
    {"is_local": false, "item": {"id": "", "type": "track", "name": "Empty Id"}},
    {"is_local": false, "item": {"id": "a", "type": "track", "name": "New Key",
      "artists": [{"name": "X"}], "album": {"name": "AX", "release_date": "2001"}}},
    {"is_local": false, "item": {"id": "c", "name": "Both"}, "track": {"id": "z", "name": "Old"}}
  ]
}"#;

#[test]
fn playlist_items_read_both_keys_keep_repeats_and_skip_what_is_not_a_track() {
    let page: Page<PlaylistEntry> = page(PLAYLIST_ITEMS);
    assert_eq!(page.next, None);
    let tracks: Vec<Track> = page
        .items
        .into_iter()
        .filter_map(PlaylistEntry::into_track)
        .collect();
    let ids: Vec<&str> = tracks.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, ["a", "b", "a", "c"]);
    assert_eq!(tracks[0].album.as_deref(), Some("AX"));
    assert_eq!(tracks[0].year, Some(2001));
    assert_eq!(tracks[1].name, "Legacy Key");
    assert_eq!(tracks[1].album, None);
}

const SAVED_ALBUMS: &str = r#"{
  "next": null,
  "items": [
    {"added_at": "2026-02-02T00:00:00Z", "album": {
      "id": "alb1", "name": "Album One", "release_date": "1999-03",
      "artists": [{"name": "Band"}, {"name": "Guest"}],
      "images": [{"url": "https://i.scdn.co/image/a300", "width": 300, "height": 300},
                 {"url": "https://i.scdn.co/image/a640", "width": 640, "height": 640}],
      "tracks": {
        "next": "https://api.spotify.com/v1/albums/alb1/tracks?offset=50&limit=50",
        "items": [
          {"id": "t1", "type": "track", "name": "One", "track_number": 1, "disc_number": 1,
           "duration_ms": 1000, "artists": [{"name": "Band"}], "is_local": false},
          {"id": "t2", "type": "track", "name": "Two", "track_number": 2, "disc_number": 1,
           "duration_ms": 2000, "artists": [{"name": "Band"}, {"name": "Guest"}]},
          null
        ]}}},
    {"album": null},
    null
  ]
}"#;

#[test]
fn saved_albums_lend_their_details_to_every_simplified_track() {
    let page: Page<SavedAlbum> = page(SAVED_ALBUMS);
    let mut parts: Vec<_> = page
        .items
        .into_iter()
        .filter_map(SavedAlbum::into_parts)
        .collect();
    assert_eq!(parts.len(), 1);
    let (album, raw, next) = parts.remove(0);
    assert_eq!(
        next.as_deref(),
        Some("https://api.spotify.com/v1/albums/alb1/tracks?offset=50&limit=50")
    );
    let tracks: Vec<Track> = raw
        .into_iter()
        .filter_map(|t| t.into_track(Some(&album)))
        .collect();
    assert_eq!(tracks.len(), 2);
    for track in &tracks {
        assert_eq!(track.album.as_deref(), Some("Album One"));
        assert_eq!(track.album_id.as_deref(), Some("alb1"));
        assert_eq!(track.album_artists, ["Band", "Guest"]);
        assert_eq!(
            track.image_url.as_deref(),
            Some("https://i.scdn.co/image/a640")
        );
        assert_eq!(track.year, Some(1999));
    }
    assert_eq!(tracks[1].artists, ["Band", "Guest"]);
    assert_eq!(tracks[1].track_number, Some(2));
}

#[test]
fn playlists_need_an_id_and_tolerate_a_missing_owner() {
    let page: Page<RawPlaylist> = page(
        r#"{"items": [
            {"id": "p1", "name": "Mine", "owner": {"id": "me"}, "collaborative": false},
            {"id": "p2", "name": "Shared", "owner": null, "collaborative": true},
            {"id": null, "name": "Broken"},
            null
        ], "next": null}"#,
    );
    let playlists: Vec<Playlist> = page
        .items
        .into_iter()
        .filter_map(RawPlaylist::into_playlist)
        .collect();
    assert_eq!(
        playlists,
        [
            Playlist {
                id: "p1".into(),
                name: "Mine".into(),
                owner_id: Some("me".into()),
                collaborative: false,
            },
            Playlist {
                id: "p2".into(),
                name: "Shared".into(),
                owner_id: None,
                collaborative: true,
            },
        ]
    );
}

fn image(url: &str, width: Option<u64>, height: Option<u64>) -> Image {
    Image {
        url: Some(url.into()),
        width,
        height,
    }
}

#[test]
fn the_largest_image_wins_and_unsized_lists_keep_the_first() {
    let images = [
        image("small", Some(64), Some(64)),
        image("big", Some(640), Some(640)),
        image("mid", Some(300), Some(300)),
    ];
    assert_eq!(largest_image(&images).as_deref(), Some("big"));
    let unsized_images = [image("first", None, None), image("second", None, None)];
    assert_eq!(largest_image(&unsized_images).as_deref(), Some("first"));
    let missing = [Image::default(), image("only", Some(10), Some(10))];
    assert_eq!(largest_image(&missing).as_deref(), Some("only"));
    assert_eq!(largest_image(&[]), None);
}

#[test]
fn the_year_is_the_first_four_digits_of_the_release_date() {
    assert_eq!(year("1987-11-12"), Some(1987));
    assert_eq!(year("1999-03"), Some(1999));
    assert_eq!(year("2001"), Some(2001));
    assert_eq!(year("0000"), None);
    assert_eq!(year("87"), None);
    assert_eq!(year("19x7-01-01"), None);
    assert_eq!(year(""), None);
}

#[test]
fn percent_encoding_keeps_only_unreserved_characters() {
    assert_eq!(encode("abc-._~XYZ019"), "abc-._~XYZ019");
    assert_eq!(
        encode("http://127.0.0.1:43819/callback"),
        "http%3A%2F%2F127.0.0.1%3A43819%2Fcallback"
    );
    assert_eq!(encode("a b+c&d=é"), "a%20b%2Bc%26d%3D%C3%A9");
    assert_eq!(decode("a%20b+c%2Bd%C3%A9"), "a b c+dé");
    assert_eq!(decode("100%"), "100%");
    assert_eq!(decode("%zz%4"), "%zz%4");
}

#[test]
fn the_pkce_challenge_matches_rfc_7636() {
    assert_eq!(
        challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
}

#[test]
fn the_authorize_url_carries_every_parameter_encoded() {
    let url = authorize_url("my client", "chal", "st/ate");
    let (base, query) = url.split_once('?').unwrap();
    assert_eq!(base, "https://accounts.spotify.com/authorize");
    let params: Vec<(&str, String)> = query
        .split('&')
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap();
            assert!(!value.contains([' ', ':', '/']));
            (key, decode(value))
        })
        .collect();
    let get = |name: &str| {
        params
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.as_str())
    };
    assert_eq!(get("response_type"), Some("code"));
    assert_eq!(get("client_id"), Some("my client"));
    assert_eq!(get("redirect_uri"), Some(REDIRECT_URI));
    assert_eq!(get("code_challenge_method"), Some("S256"));
    assert_eq!(get("code_challenge"), Some("chal"));
    assert_eq!(get("state"), Some("st/ate"));
    assert_eq!(get("scope"), Some(SCOPES));
}

#[test]
fn callback_request_lines_yield_code_state_and_error() {
    assert_eq!(
        parse_callback("GET /callback?code=AQB%2Dx_y&state=s%2B1 HTTP/1.1"),
        Some(Callback {
            code: Some("AQB-x_y".into()),
            state: Some("s+1".into()),
            error: None,
        })
    );
    assert_eq!(
        parse_callback("GET /callback?error=access_denied&state=abc HTTP/1.1"),
        Some(Callback {
            code: None,
            state: Some("abc".into()),
            error: Some("access_denied".into()),
        })
    );
    assert_eq!(
        parse_callback("GET /callback HTTP/1.1"),
        Some(Callback::default())
    );
    assert_eq!(parse_callback("GET /favicon.ico HTTP/1.1"), None);
    assert_eq!(parse_callback("GET /callbackx?code=1 HTTP/1.1"), None);
    assert_eq!(parse_callback("POST /callback?code=1 HTTP/1.1"), None);
    assert_eq!(parse_callback(""), None);
}

fn get(port: u16, target: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    write!(
        stream,
        "GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"
    )
    .unwrap();
    let mut reply = String::new();
    let _ = stream.read_to_string(&mut reply);
    reply
}

fn ephemeral_login() -> (PendingLogin, u16) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    (
        PendingLogin::with_listener(listener, "client").unwrap(),
        port,
    )
}

#[test]
fn a_callback_with_a_foreign_state_fails_after_other_paths_get_a_404() {
    let (login, port) = ephemeral_login();
    let browser = std::thread::spawn(move || {
        let favicon = get(port, "/favicon.ico");
        let callback = get(port, "/callback?code=abc&state=forged");
        (favicon, callback)
    });
    let result = login.finish(Duration::from_secs(20), &|| false);
    let (favicon, callback) = browser.join().unwrap();
    assert!(favicon.starts_with("HTTP/1.1 404"), "{favicon}");
    assert!(callback.starts_with("HTTP/1.1 400"), "{callback}");
    assert!(callback.contains("could not connect to Spotify"));
    assert!(matches!(result, Err(Error::Server(_))), "{result:?}");
}

#[test]
fn a_denied_consent_is_an_auth_error() {
    let (login, port) = ephemeral_login();
    let state = login
        .url()
        .split('&')
        .find_map(|pair| pair.strip_prefix("state="))
        .unwrap()
        .to_string();
    let browser = std::thread::spawn(move || {
        get(
            port,
            &format!("/callback?error=access_denied&state={state}"),
        )
    });
    let result = login.finish(Duration::from_secs(20), &|| false);
    browser.join().unwrap();
    assert_eq!(result.unwrap_err(), Error::Auth);
}

#[test]
fn finishing_stops_on_cancel_and_on_timeout() {
    let (login, _) = ephemeral_login();
    let result = login.finish(Duration::from_secs(20), &|| true);
    assert!(matches!(result, Err(Error::Server(_))));
    let (login, _) = ephemeral_login();
    let result = login.finish(Duration::from_millis(250), &|| false);
    assert!(matches!(result, Err(Error::Transient(_))));
}

#[test]
fn begin_login_binds_the_redirect_port_and_reports_a_conflict() {
    let _guard = FIXED_PORT.lock().unwrap_or_else(|p| p.into_inner());
    let login = match begin_login("client") {
        Ok(login) => login,
        Err(Error::Server(message)) if message.contains("in use") => {
            eprintln!("skipped: port {REDIRECT_PORT} is busy");
            return;
        }
        Err(other) => panic!("{other:?}"),
    };
    assert!(
        login
            .url()
            .starts_with("https://accounts.spotify.com/authorize?")
    );
    match begin_login("client") {
        Err(Error::Server(message)) => assert!(message.contains("43819"), "{message}"),
        other => panic!("{other:?}"),
    }
    let browser = std::thread::spawn(|| get(REDIRECT_PORT, "/callback?code=abc&state=wrong"));
    let result = login.finish(Duration::from_secs(20), &|| false);
    browser.join().unwrap();
    assert!(matches!(result, Err(Error::Server(_))), "{result:?}");
    assert_eq!(
        begin_login(" ").unwrap_err(),
        Error::Server("enter the Client ID of your Spotify app".into())
    );
}

fn tokens(user: &str, expires_in: u64) -> Tokens {
    Tokens {
        client_id: "client".into(),
        user_id: user.into(),
        refresh_token: "refresh-secret".into(),
        access_token: "access-secret".into(),
        expires_at: session::now() + expires_in,
    }
}

#[test]
fn the_token_file_is_sealed_and_reads_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested/spotify.json");
    let saved = tokens("alice", 3600);
    session::write_tokens(&path, &saved).unwrap();
    let raw = std::fs::read_to_string(&path).unwrap();
    assert!(!raw.contains("refresh-secret"));
    assert!(!raw.contains("access-secret"));
    assert!(raw.contains("alice"));
    assert!(session::read_tokens(&path).unwrap() == saved);
    assert!(!dir.path().join("nested/spotify.json.tmp").exists());
}

#[test]
fn a_missing_or_broken_token_file_is_an_auth_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("spotify.json");
    assert_eq!(session::read_tokens(&path).unwrap_err(), Error::Auth);
    std::fs::write(&path, "{not json").unwrap();
    assert_eq!(session::read_tokens(&path).unwrap_err(), Error::Auth);
    std::fs::write(&path, r#"{"refresh_token": ""}"#).unwrap();
    assert_eq!(session::read_tokens(&path).unwrap_err(), Error::Auth);
}

fn config(path: &Path, user: &str) -> Config {
    Config {
        client_id: "client".into(),
        user_id: user.into(),
        token_file: path.to_path_buf(),
    }
}

#[test]
fn clients_share_one_session_per_token_file_and_check_the_account() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("spotify.json");
    let account = Account {
        user_id: "alice".into(),
        display_name: "Alice".into(),
        tokens: tokens("alice", 3600),
    };
    save_account(&account, &path).unwrap();
    let first = Client::new(&config(&path, "alice"));
    let second = Client::new(&config(&path, "alice"));
    assert!(Arc::ptr_eq(&first.session, &second.session));
    assert_eq!(
        first.session.access_token("client", "alice", None).unwrap(),
        "access-secret"
    );
    let stranger = Client::new(&config(&path, "bob"));
    assert_eq!(
        stranger.session.access_token("client", "bob", None),
        Err(Error::Auth)
    );

    let relogin = Account {
        tokens: Tokens {
            access_token: "newer".into(),
            ..tokens("alice", 3600)
        },
        ..account
    };
    save_account(&relogin, &path).unwrap();
    assert_eq!(
        second
            .session
            .access_token("client", "alice", None)
            .unwrap(),
        "newer"
    );

    forget(&path);
    assert!(!path.exists());
    assert_eq!(
        first.session.access_token("client", "alice", None),
        Err(Error::Auth)
    );
    let fresh = Client::new(&config(&path, "alice"));
    assert!(!Arc::ptr_eq(&first.session, &fresh.session));
    assert_eq!(
        fresh.session.access_token("client", "alice", None),
        Err(Error::Auth)
    );
    assert!(!format!("{relogin:?}").contains("newer"));
}

#[test]
fn only_spotify_image_hosts_are_downloaded() {
    assert!(allowed_image("https://i.scdn.co/image/ab67616d0000b273"));
    assert!(allowed_image("https://image-cdn-ak.spotifycdn.com/image/x"));
    assert!(allowed_image("https://mosaic.spotifycdn.com/x?y=1"));
    assert!(!allowed_image("http://i.scdn.co/image/x"));
    assert!(!allowed_image("https://spotifycdn.com/x"));
    assert!(!allowed_image("https://evil.com/i.scdn.co/x"));
    assert!(!allowed_image("https://i.scdn.co.evil.com/x"));
    assert!(!allowed_image("https://i.scdn.co@evil.com/x"));
    assert!(!allowed_image("https://i.scdn.co:8443/x"));
    assert!(!allowed_image("https://evilspotifycdn.com/x"));
    assert!(!allowed_image("file:///etc/passwd"));
}

#[test]
fn retry_after_is_capped_and_errors_are_short_and_redacted() {
    assert_eq!(parse_retry_after("3"), Some(3));
    assert_eq!(parse_retry_after(" 120 "), Some(30));
    assert_eq!(parse_retry_after("soon"), None);
    assert_eq!(
        parse_error_message(br#"{"error": {"status": 403, "message": "Forbidden"}}"#).as_deref(),
        Some("Forbidden")
    );
    assert_eq!(
        parse_error_message(
            br#"{"error": "invalid_grant", "error_description": "see https://x/y?token=abc now"}"#
        )
        .as_deref(),
        Some("see https://x/y now")
    );
    let long = format!(r#"{{"error": {{"message": "{}"}}}}"#, "x".repeat(500));
    assert_eq!(parse_error_message(long.as_bytes()).unwrap().len(), 200);
    assert_eq!(parse_error_message(b"<html>"), None);
}

#[test]
fn remaining_offsets_plans_concurrent_pages_only_when_worthwhile() {
    let next = "https://api.spotify.com/v1/me/tracks?offset=50&limit=50";
    assert_eq!(
        remaining_offsets(next, Some(220), Some(50)),
        Some((50, vec![50, 100, 150, 200]))
    );
    // Single remaining page stays on the sequential path.
    assert_eq!(remaining_offsets(next, Some(90), Some(50)), None);
    assert_eq!(remaining_offsets(next, Some(50), Some(50)), None);
    assert_eq!(remaining_offsets(next, None, Some(50)), None);
    assert_eq!(remaining_offsets(next, Some(200), Some(0)), None);
    // Foreign host or cursor-only next URLs stay on the sequential path.
    assert_eq!(
        remaining_offsets("https://evil.example/?offset=50", Some(200), Some(50)),
        None
    );
    assert_eq!(
        remaining_offsets(
            "https://api.spotify.com/v1/me/following?after=abc",
            Some(200),
            Some(50)
        ),
        None
    );
}

#[test]
fn rate_gate_delays_waiters_after_backoff() {
    let gate = http::RateGate::default();
    let started = std::time::Instant::now();
    gate.backoff(Duration::from_millis(40));
    gate.wait();
    assert!(started.elapsed() >= Duration::from_millis(30));
}
