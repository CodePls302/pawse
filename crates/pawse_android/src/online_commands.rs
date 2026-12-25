//! The commands that need somebody else: servers and accounts, the cache, covers, artists
//! and headphones. What is sent about listening is in `scrobble_commands.rs`.
//!
//! What takes long runs as a job and is asked about; `changed` events say when to ask.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use app_core::covers::folder;
use app_core::covers::plan::{self, Job, Skip};
use app_core::fuzzy::fuzzy_sorted;
use artist_info::{ArtistFacts, Lookup};
use cover_search::{Candidate, Finder};
use i18n::{equalizer_strings, streaming_strings, strings, tools_strings};
use music_library::{LibraryRepository, Track};
use nucleo_matcher::{Config, Matcher};
use online::accounts::{
    NETWORK_CACHE_CHOICES_GB, SubsonicServer, UNLIMITED_CACHE_GB, YouTubeMusicAccount,
    replace_or_push,
};
use online::artists::{self, Indexed, Step};
use online::connect;
use online::export::{self, AlbumMeta, ExportPlan};
use online::servers::{PlaylistScope, RemoteServer, ServerKind, describe_dlna};
use online::{fill, headphones};
use serde_json::{Value, json};

use crate::app::{App, lock};
use crate::commands::{Answer, Args, put_cover, skip_text, text_of};
use crate::events;
use crate::jobs::Progress;
use crate::network::{Condition, Network, describe};
use crate::scrobble_commands;

const SPOTIFY_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const HEADPHONES_SHOWN: usize = 60;

/// What the online pages remember between two commands.
#[derive(Default)]
pub struct Desk {
    found_dlna: Mutex<Vec<dlna::Device>>,
    youtube: Mutex<Option<(String, Vec<youtube_music::Account>)>>,
    headphones: OnceLock<Vec<autoeq::Entry>>,
    covers: Mutex<Covers>,
    artists: OnceLock<Lookup>,
}

#[derive(Default)]
struct Covers {
    found: BTreeMap<i64, FoundCover>,
    skipped: Vec<String>,
    written: usize,
    /// Of how many albums, once a search is over.
    searched: Option<(usize, usize)>,
}

#[derive(Clone)]
struct FoundCover {
    job: Job,
    candidate: Candidate,
    exact: bool,
    picked: bool,
    thumb: PathBuf,
}

/// `None` for a command that is not one of these.
pub fn run(app: &'static App, group: &str, action: &str, args: &Args) -> Option<Answer> {
    Some(match group {
        "servers" => servers(app, action, args),
        "torrent" => torrent(app, action, args),
        "spotify" => spotify(app, action, args),
        "youtube" => youtube(app, action, args),
        "cache" => cache(app, action, args),
        "album" => album(app, action, args),
        "sync" => playlists(app, action, args),
        "cover" => covers(app, action, args),
        "artist" => artist(app, action, args),
        "headphones" => pick_headphones(app, action, args),
        // What goes on whatever page is open, in words.
        "job" if action == "list" => {
            let s = strings();
            let text = |name: &str, done: u64, all: u64| {
                let (done, all) = (s.size(done), s.size(all));
                if name.starts_with("move:") {
                    s.album_to_local_progress(&done, &all)
                } else {
                    s.cache_fill_progress(&done, &all)
                }
            };
            let running = app.jobs.of_kinds(&["fill:", "move:"]);
            Ok(running
                .iter()
                .map(|(name, (done, all))| json!([name, text(name, *done, *all)]))
                .collect())
        }
        "job" => {
            let name = args.text("job").unwrap_or_default();
            if action == "stop" {
                app.jobs.stop(name);
            }
            Ok(app.jobs.state(name))
        }
        "scrobble" => scrobble_commands::run(app, action, args),
        _ => return None,
    })
}

fn unknown(command: &str, action: &str) -> Answer {
    Err(format!("no such command: {command}.{action}"))
}

fn reached<T>(answer: Result<T, online::servers::RemoteError>) -> Result<T, String> {
    answer.map_err(|error| describe(&error))
}

// Servers.

fn server_row(app: &App, server: &RemoteServer, tracks: &HashMap<String, i64>) -> Value {
    let (key, kind, s) = (server.key(), server.kind(), strings());
    let condition = app.network.condition(&key);
    let (state, status) = match &condition {
        Condition::Fine => ("fine", String::new()),
        Condition::Syncing => ("syncing", s.source_syncing.to_string()),
        Condition::Covers(done, total) => ("syncing", s.source_syncing_covers(*done, *total)),
        Condition::Failed(why) => ("failed", why.clone()),
    };
    let peers = kind
        .has_peers()
        .then(|| server.config.client().peers())
        .flatten();
    json!({
        "key": key,
        "kind": kind.as_str(),
        "title": kind.title(),
        "name": if kind.titled_by_name() { &server.name } else { &server.uri },
        "state": state,
        "status": status,
        "count": s.n_tracks(tracks.get(&key).copied().unwrap_or(0)),
        "peers": peers.map(|peers| s.torrent_peers(peers.connected, peers.known)),
        "open_text": Network::is_open_text(server),
        "syncs": kind.manual_sync(),
        "playlists": kind.imports_playlists(),
        "stars": kind.imports_favorites(),
        "plays": kind.reports_plays(),
        "likes": kind.sends_favorites(),
        "note": lock(&app.network.notes).get(&key),
    })
}

fn servers(app: &App, action: &str, args: &Args) -> Answer {
    let network = &app.network;
    match action {
        "list" => {
            let sources = app.library.repo().sources().map_err(text_of)?;
            let configured = network.servers();
            let tracks = configured
                .iter()
                .filter_map(|server| {
                    let own = sources
                        .iter()
                        .find(|s| s.kind == server.kind().as_str() && s.uri == server.uri)?;
                    Some((server.key(), own.track_count))
                })
                .collect();
            let rows: Vec<Value> = configured
                .iter()
                .map(|server| server_row(app, server, &tracks))
                .collect();
            Ok(json!({ "servers": rows, "open": network.vault.is_open() }))
        }
        "add_jellyfin" | "add_subsonic" => {
            let (url, user) = (args.text("url")?.trim(), args.text("username")?.trim());
            let password = args.maybe_text("password").unwrap_or_default();
            if url.is_empty() || user.is_empty() {
                return Err(strings().server_fill_fields.to_string());
            }
            let url = connect::server_url(url);
            let key = if action == "add_jellyfin" {
                let server = reached(connect::jellyfin(&url, user, password))?;
                let key = online::accounts::jellyfin_remote(&server).key();
                network.vault.change(|accounts| {
                    replace_or_push(&mut accounts.jellyfin_servers, server, |s| s.source_uri());
                })?;
                key
            } else {
                let server = SubsonicServer {
                    url,
                    username: user.to_string(),
                    password: password.to_string(),
                };
                reached(connect::subsonic(&server))?;
                let key = online::accounts::subsonic_remote(&server).key();
                network.vault.change(|accounts| {
                    replace_or_push(&mut accounts.subsonic_servers, server, |s| s.source_uri());
                })?;
                key
            };
            network.added(&key);
            Ok(json!(key))
        }
        "discover" => {
            let found = dlna::discover(dlna::DISCOVER_TIMEOUT);
            let known: Vec<String> = network.vault.with(|accounts| {
                let own = accounts.dlna_servers.iter();
                own.map(|server| server.source_uri()).collect()
            });
            let rows = found
                .iter()
                .map(|device| {
                    json!({
                        "name": device.name,
                        "model": device.model,
                        "address": device.location,
                        "known": known.contains(&device.udn.trim().to_ascii_lowercase()),
                    })
                })
                .collect();
            *lock(&app.desk.found_dlna) = found;
            Ok(rows)
        }
        "add_dlna" => {
            let address = args.text("address")?.trim();
            let found = lock(&app.desk.found_dlna)
                .iter()
                .find(|device| device.location == address)
                .cloned();
            let device = match found {
                Some(device) => device,
                None => reached(describe_dlna(address))?,
            };
            let server = reached(connect::dlna(device))?;
            let key = online::accounts::dlna_remote(&server).key();
            network.vault.change(|accounts| {
                replace_or_push(&mut accounts.dlna_servers, server, |s| s.source_uri());
            })?;
            network.added(&key);
            Ok(json!(key))
        }
        "remove" => network.remove(args.text("server")?).map(|()| Value::Null),
        "sync" => {
            let mut wanted = network.servers();
            if let Some(key) = args.maybe_text("server") {
                wanted.retain(|server| server.key() == key);
            }
            network.sync.sync(wanted);
            Ok(Value::Null)
        }
        "catch_up" => {
            network.catch_up();
            Ok(Value::Null)
        }
        _ => unknown("servers", action),
    }
}

fn torrent(app: &App, action: &str, args: &Args) -> Answer {
    if action != "add" {
        return unknown("torrent", action);
    }
    let input = match args.maybe_text("file") {
        Some(file) => ::torrent::Input::File(std::fs::read(file).map_err(text_of)?),
        None => connect::parse_magnet(args.text("magnet")?)
            .ok_or_else(|| strings().torrent_invalid.to_string())?,
    };
    // Finding somebody who has it can take minutes.
    let network = Arc::clone(&app.network);
    app.jobs.run("torrent", move |_| {
        let source = reached(connect::torrent(&network.torrents, input))?;
        let key = online::accounts::torrent_remote(&source, &network.torrents).key();
        network.vault.change(|accounts| {
            replace_or_push(&mut accounts.torrent_sources, source, |s| s.source_uri());
        })?;
        network.added(&key);
        Ok(())
    });
    Ok(Value::Null)
}

fn warm_up(network: &Network) {
    let cookie = network.vault.with(|accounts| {
        let first = accounts.youtube_music_accounts.first();
        first.map(|account| account.cookie.clone())
    });
    connect::warm_up(cookie.as_deref());
}

fn spotify(app: &App, action: &str, args: &Args) -> Answer {
    let error = |error: spotify::Error| match error {
        spotify::Error::Auth => strings().server_auth_failed.to_string(),
        other => other.to_string(),
    };
    match action {
        "about" => Ok(json!({
            "redirect": spotify::REDIRECT_URI,
            "dashboard": spotify::DASHBOARD_URL,
        })),
        // The browser comes back to a port of this app, so the wait outlives the command.
        "begin" => {
            let client_id = args.text("client_id")?.trim().to_string();
            if !connect::valid_client_id(&client_id) {
                return Err(streaming_strings().spotify_fill_client_id.to_string());
            }
            if app.jobs.progress("spotify").is_some() {
                return Err(streaming_strings().spotify_waiting.to_string());
            }
            let pending = spotify::begin_login(&client_id).map_err(error)?;
            let url = pending.url().to_string();
            let network = Arc::clone(&app.network);
            app.jobs.run("spotify", move |progress| {
                let cancelled = || progress.is_stopped();
                let account = pending.finish(SPOTIFY_TIMEOUT, &cancelled).map_err(error)?;
                if progress.is_stopped() {
                    return Ok(());
                }
                let account = connect::spotify(client_id, &account).map_err(error)?;
                let key = format!("{}:{}", ServerKind::Spotify.as_str(), account.source_uri());
                network.vault.change(|accounts| {
                    replace_or_push(&mut accounts.spotify_accounts, account, |s| s.source_uri());
                })?;
                network.added(&key);
                warm_up(&network);
                Ok(())
            });
            Ok(json!(url))
        }
        _ => unknown("spotify", action),
    }
}

fn youtube(app: &App, action: &str, args: &Args) -> Answer {
    let s = streaming_strings();
    let error = |error: youtube_music::Error| match error {
        youtube_music::Error::Auth => s.youtube_not_signed_in.to_string(),
        other => other.to_string(),
    };
    match action {
        "accounts" => {
            let jar = youtube_music::Jar::parse(args.text("cookie")?);
            if !jar.signed_in() {
                return Err(s.youtube_fill_cookie.to_string());
            }
            let (accounts, cookie) = connect::youtube_accounts(&jar).map_err(error)?;
            let labels = accounts.iter().map(|account| account.label()).collect();
            *lock(&app.desk.youtube) = Some((cookie, accounts));
            Ok(labels)
        }
        "choose" => {
            let at = args.index("at")?;
            let kept = lock(&app.desk.youtube).clone();
            let (cookie, choices) = kept.ok_or_else(|| s.youtube_fill_cookie.to_string())?;
            let picked = choices.get(at).ok_or("no such account")?;
            let checked = youtube_music::Client::new(&youtube_music::Config {
                cookie: cookie.clone(),
                auth_user: picked.auth_user,
                page_id: picked.page_id.clone(),
            })
            .account()
            .map_err(error)?;
            if !connect::confirms_youtube_choice(picked, &checked, &choices) {
                return Err(s.youtube_wrong_account.to_string());
            }
            let account = YouTubeMusicAccount {
                name: checked.name,
                handle: checked.handle.or_else(|| picked.handle.clone()),
                cookie,
                browser: None,
                auth_user: checked.auth_user,
                page_id: checked.page_id,
            };
            let key = online::accounts::youtube_music_remote(&account).key();
            app.network.vault.change(|accounts| {
                replace_or_push(&mut accounts.youtube_music_accounts, account, |s| {
                    s.source_uri()
                });
            })?;
            *lock(&app.desk.youtube) = None;
            app.network.added(&key);
            let network = Arc::clone(&app.network);
            crate::network::aside(move || warm_up(&network));
            Ok(json!(key))
        }
        _ => unknown("youtube", action),
    }
}

// The cache.

fn tracks_of(app: &App, args: &Args) -> Result<(String, Vec<Track>), String> {
    let repo = app.library.repo();
    let (kind, id) = (args.text("kind")?, args.maybe_id("id").unwrap_or(0));
    let tracks = match kind {
        "album" => repo.tracks_for_album(id),
        "artist" => {
            let grouping = app.settings.with(|settings| settings.artists_grouping);
            repo.tracks_by_artist(id, grouping)
        }
        "playlist" => repo.tracks_for_playlist(id),
        "liked" => repo.liked_tracks(),
        _ => return Err(format!("no such kind: {kind}")),
    };
    Ok((format!("fill:{kind}:{id}"), tracks.map_err(text_of)?))
}

/// Fetch `files` one after another. What has arrived stays, also when this is stopped.
fn save_to_cache(app: &App, job: &str, files: Vec<(PathBuf, u64)>) {
    let media = app.network.media.clone();
    app.jobs.run(job, move |progress| {
        progress.expect(files.iter().map(|(_, size)| size).sum());
        let mut failed = None;
        for (path, size) in files {
            if progress.is_stopped() {
                break;
            }
            if let Err(error) = media.resolve(&path, &|| progress.is_stopped()) {
                failed.get_or_insert(error);
            }
            progress.advance(size);
        }
        failed.map_or(Ok(()), Err)
    });
}

fn progress_text(app: &App, job: &str, text: impl Fn(&str, &str) -> String) -> Option<String> {
    let (done, total) = app.jobs.progress(job)?;
    Some(text(&strings().size(done), &strings().size(total)))
}

fn cache(app: &App, action: &str, args: &Args) -> Answer {
    let media = &app.network.media;
    let s = strings();
    match action {
        "info" => {
            let label = |gb: u32| match gb {
                UNLIMITED_CACHE_GB => s.cache_unlimited.to_string(),
                gb => s.size(u64::from(gb) << 30),
            };
            Ok(json!({
                "used": s.size(media.cache_size()),
                "choices": NETWORK_CACHE_CHOICES_GB.map(|gb| json!([gb, label(gb)])),
            }))
        }
        "clear" => {
            media.clear_cache();
            Ok(json!(s.size(media.cache_size())))
        }
        // What a page needs to offer saving: nothing if none of it is on a server.
        "state" => {
            let (job, tracks) = tracks_of(app, args)?;
            let running = progress_text(app, &job, |done, all| s.cache_fill_progress(done, all));
            Ok(json!({
                "remote": export::has_remote(&tracks),
                "missing": fill::has_missing(&tracks, media),
                "running": running,
                "job": job,
            }))
        }
        "fill" => {
            let (job, tracks) = tracks_of(app, args)?;
            let plan = fill::plan(&tracks, media, app.library.repo());
            let limit = app.settings.with(|s| s.network_cache_bytes());
            let fitting = plan.fitting(limit);
            if fitting < plan.files.len() && !args.on("part") {
                let (all, limit) = (s.size(plan.total()), s.size(limit));
                return Ok(json!({
                    "too_big": s.cache_fill_too_big(&all, &limit, fitting, plan.files.len()),
                    "fits": fitting,
                }));
            }
            if fitting > 0 {
                save_to_cache(app, &job, plan.entries(fitting));
            }
            Ok(json!({}))
        }
        _ => unknown("cache", action),
    }
}

/// Moving an album from a server into a folder of the phone.
fn album(app: &App, action: &str, args: &Args) -> Answer {
    let id = args.id("album")?;
    let job = format!("move:{id}");
    let s = strings();
    match action {
        "state" => {
            let tracks = app.library.repo().tracks_for_album(id).map_err(text_of)?;
            let running =
                progress_text(app, &job, |done, all| s.album_to_local_progress(done, all));
            Ok(json!({
                "remote": export::has_remote(&tracks),
                "folders": app.settings.with(|settings| settings.music_folders.clone()),
                "running": running,
                "job": job,
            }))
        }
        "move" => {
            let root = PathBuf::from(args.text("folder")?);
            let repo = app.library.shared_repo();
            let albums = repo.albums().map_err(text_of)?;
            let summary = albums.into_iter().find(|album| album.id == id);
            let summary = summary.ok_or_else(|| s.unknown.to_string())?;
            let tracks = repo.tracks_for_album(id).map_err(text_of)?;
            let meta = AlbumMeta {
                id,
                title: summary.title,
                artist: summary.artist_name,
                year: summary.year,
                genre: repo.album_genres(id).map_err(text_of)?.into_iter().next(),
                cover_art_id: summary.cover_art_id,
            };
            if tracks.iter().any(|track| track.is_cue) && !takes_cue_sheets(&root) {
                return Err(i18n::android_strings().only_music_here.to_string());
            }
            let media = app.network.media.clone();
            app.jobs.run(&job, move |progress| {
                let (plan, cover) = export::plan(&*repo, &meta, &tracks);
                progress.expect(plan.total());
                let (mut placed, mut failed) = (0, None);
                for entry in &plan.entries {
                    if progress.is_stopped() {
                        break;
                    }
                    match export::place(&media, entry, &root, &|| progress.is_stopped()) {
                        Ok(()) => placed += 1,
                        Err(error) => {
                            failed.get_or_insert(error);
                        }
                    }
                    progress.advance(entry.size);
                }
                let folder = root.join(&plan.dir);
                if placed > 0 {
                    if let Some(cover) = cover
                        && !export::write_cover(&folder, &cover)
                    {
                        cover_into_files(&plan, &root, &cover);
                    }
                    events::files(&folder);
                }
                match failed {
                    _ if progress.is_stopped() => {}
                    Some(error) => events::say(&strings().album_to_local_failed(&error)),
                    None => {
                        let place = folder.to_string_lossy();
                        events::say(&strings().album_to_local_done(&place));
                    }
                }
                Ok(())
            });
            Ok(Value::Null)
        }
        _ => unknown("album", action),
    }
}

/// Whether a cue sheet could be put there. Without one, an album in a single file would lose
/// its tracks, so this is asked before anything moves.
fn takes_cue_sheets(root: &Path) -> bool {
    let probe = root.join("pawse-probe.cue");
    let _ = std::fs::create_dir_all(root);
    let taken = std::fs::write(&probe, "").is_ok();
    let _ = std::fs::remove_file(&probe);
    taken
}

/// Without access to all files, Android lets an app put music into the music folder but no
/// pictures. The files are the app's own there, so the cover can go into them.
fn cover_into_files(plan: &ExportPlan, root: &Path, cover: &[u8]) {
    for entry in &plan.entries {
        let file = root.join(&entry.target);
        if file.is_file()
            && music_indexer::metadata::extract_embedded_cover(&file).is_none()
            && let Err(error) = tag_writer::write_cover(&file, cover)
        {
            log::warn!("no cover written into {}: {error}", file.display());
        }
    }
}

/// Playlists of servers. The settings of following them are ordinary settings.
fn playlists(app: &App, action: &str, args: &Args) -> Answer {
    let network = &app.network;
    let scope = if args.on("all") {
        PlaylistScope::All
    } else {
        PlaylistScope::Mine
    };
    match action {
        "import" => {
            let key = args.text("server")?;
            let server = network
                .server(key)
                .ok_or_else(|| strings().unknown.to_string())?;
            lock(&network.notes).insert(key.to_string(), strings().scrobble_importing.to_string());
            network.sync.import_playlists(server, scope);
        }
        "stars" => {
            let key = args.text("server")?;
            let server = network
                .server(key)
                .ok_or_else(|| strings().unknown.to_string())?;
            lock(&network.notes).insert(key.to_string(), strings().scrobble_importing.to_string());
            network.sync.import_stars(server);
        }
        "now" => network.follow_playlists(None, true),
        // Whether there is a server a playlist could have come from.
        "possible" => return Ok(json!(network.has_kind(ServerKind::imports_playlists))),
        "refresh" => {
            let id = args.id("playlist")?;
            let all = app.library.repo().playlists().map_err(text_of)?;
            let playlist = all.into_iter().find(|playlist| playlist.id == id);
            network.refresh_playlist(playlist.ok_or_else(|| strings().unknown.to_string())?);
        }
        _ => return unknown("sync", action),
    }
    Ok(Value::Null)
}

// Covers.

fn thumbs() -> PathBuf {
    online::paths::cache().join("found_covers")
}

fn album_line(artist: &str, title: &str) -> String {
    format!("{artist} – {title}")
}

fn look_for(finder: &mut Finder, job: &Job) -> Result<FoundCover, Skip> {
    let found = finder
        .find(&job.album.artist, &job.album.title)
        .map_err(|error| Skip::SearchFailed(error.to_string()))?
        .ok_or(Skip::NotFound)?;
    let thumb = thumbs().join(job.album.album_id.to_string());
    std::fs::create_dir_all(thumbs())
        .and_then(|()| std::fs::write(&thumb, &found.thumbnail))
        .map_err(|error| Skip::WriteFailed(error.to_string()))?;
    Ok(FoundCover {
        job: job.clone(),
        candidate: found.candidate,
        exact: found.exact,
        picked: found.exact,
        thumb,
    })
}

fn save_found(app: &App, finder: &Finder, found: &FoundCover) -> Result<PathBuf, Skip> {
    let bytes = finder
        .download(&found.candidate)
        .map_err(|error| Skip::DownloadFailed(error.to_string()))?;
    put_cover(&app.library, &found.job, &bytes)
}

fn found_row(found: &FoundCover) -> Value {
    let album = &found.job.album;
    json!({
        "album": album.album_id,
        "name": album_line(&album.artist, &album.title),
        "found": album_line(&found.candidate.artist, &found.candidate.album),
        "exact": found.exact,
        "picked": found.picked,
        "thumb": found.thumb.to_string_lossy(),
    })
}

fn covers(app: &'static App, action: &str, args: &Args) -> Answer {
    let s = tools_strings();
    let desk = &app.desk.covers;
    match action {
        "look" => {
            let id = args.id("album")?;
            let plan = crate::commands::cover_plan(app.library.repo(), Some(id))?;
            let Some(job) = plan.jobs.first() else {
                let skip = plan
                    .skipped
                    .first()
                    .map_or(&Skip::NotFound, |(_, skip)| skip);
                return Err(skip_text(skip));
            };
            let found = look_for(&mut Finder::new(), job).map_err(|skip| skip_text(&skip))?;
            let row = found_row(&found);
            lock(desk).found.insert(id, found);
            Ok(row)
        }
        "take" => {
            let id = args.id("album")?;
            let found = lock(desk).found.get(&id).cloned();
            let found = found.ok_or_else(|| skip_text(&Skip::NotFound))?;
            save_found(app, &Finder::new(), &found).map_err(|skip| skip_text(&skip))?;
            lock(desk).found.remove(&id);
            app.library.forget();
            Ok(Value::Null)
        }
        "state" => {
            let desk = lock(desk);
            let running = app.jobs.progress("find_covers");
            let saving = app.jobs.progress("save_covers");
            let status = match (running, saving, desk.searched) {
                (Some((done, total)), _, _) => s.covers_searching(done as usize, total as usize),
                (_, Some((done, total)), _) => s.covers_applying(done as usize, total as usize),
                (_, _, Some((_, 0))) => s.covers_none_missing.to_string(),
                (_, _, Some((found, of))) if desk.written > 0 => {
                    s.covers_summary(found, of, desk.written)
                }
                (_, _, Some((found, of))) => s.covers_found(found, of),
                _ => String::new(),
            };
            Ok(json!({
                "status": status,
                "running": running.or(saving).is_some(),
                "found": desk.found.values().map(found_row).collect::<Vec<_>>(),
                "skipped": desk.skipped,
            }))
        }
        "pick" => {
            let wanted = args.maybe_id("album");
            for (id, found) in &mut lock(desk).found {
                if wanted.is_none_or(|wanted| wanted == *id) {
                    found.picked = args.on("on");
                }
            }
            Ok(Value::Null)
        }
        "find_all" => {
            *lock(desk) = Covers::default();
            app.jobs
                .run("find_covers", move |progress| find_all(app, progress));
            Ok(Value::Null)
        }
        "save_all" => {
            app.jobs.run("save_covers", move |progress| {
                save_all(app, progress);
                Ok(())
            });
            Ok(Value::Null)
        }
        "stop" => {
            app.jobs.stop("find_covers");
            app.jobs.stop("save_covers");
            Ok(Value::Null)
        }
        _ => unknown("cover", action),
    }
}

fn skipped_line(album: &plan::AlbumRef, skip: &Skip) -> String {
    format!(
        "{}: {}",
        album_line(&album.artist, &album.title),
        skip_text(skip)
    )
}

fn find_all(app: &App, progress: &Progress) -> Result<(), String> {
    let desk = &app.desk.covers;
    let plan = crate::commands::cover_plan(app.library.repo(), None)?;
    let mut jobs = Vec::new();
    {
        let mut desk = lock(desk);
        for (album, skip) in &plan.skipped {
            desk.skipped.push(skipped_line(album, skip));
        }
        for job in plan.jobs {
            match folder::check(&job.folder) {
                Ok(()) => jobs.push(job),
                Err(skip) => desk.skipped.push(skipped_line(&job.album, &skip)),
            }
        }
    }
    progress.expect(jobs.len() as u64);
    let (mut finder, mut done, mut hits) = (Finder::new(), 0, 0);
    for job in &jobs {
        if progress.is_stopped() {
            break;
        }
        let found = look_for(&mut finder, job);
        done += 1;
        {
            let mut desk = lock(desk);
            match found {
                Ok(found) => {
                    hits += 1;
                    desk.found.insert(job.album.album_id, found);
                }
                Err(skip) => desk.skipped.push(skipped_line(&job.album, &skip)),
            }
        }
        progress.advance(1);
    }
    lock(desk).searched = Some((hits, done));
    Ok(())
}

fn save_all(app: &App, progress: &Progress) {
    let picked: Vec<FoundCover> = {
        let desk = lock(&app.desk.covers);
        desk.found
            .values()
            .filter(|found| found.picked)
            .cloned()
            .collect()
    };
    progress.expect(picked.len() as u64);
    let finder = Finder::new();
    let mut written = 0;
    for found in picked {
        if progress.is_stopped() {
            break;
        }
        let saved = save_found(app, &finder, &found);
        {
            let mut desk = lock(&app.desk.covers);
            desk.found.remove(&found.job.album.album_id);
            match saved {
                Ok(_) => {
                    written += 1;
                    desk.written += 1;
                }
                Err(skip) => desk.skipped.push(skipped_line(&found.job.album, &skip)),
            }
        }
        progress.advance(1);
    }
    if written > 0 {
        app.library.forget();
        events::library();
    }
}

// Artists.

/// Photo and facts of an artist. Asked for with `find`, they are looked up when missing; the
/// answer comes as an `artist` event.
fn artist(app: &'static App, action: &str, args: &Args) -> Answer {
    let allowed = app.settings.with(|s| s.artist_info_from_internet);
    let lookup = || app.desk.artists.get_or_init(Lookup::new);
    let repo = app.library.repo();
    match action {
        "info" => {
            let id = args.id("artist")?;
            let name = repo.artist_name(id).map_err(text_of)?;
            let (Some(name), true) = (name, allowed) else {
                return Ok(json!({ "photo": false, "lines": [] }));
            };
            let row = repo.artist_info(&name).map_err(text_of)?;
            let looking = row.as_ref().is_none_or(|row| row.photo_pending)
                && args.on("find")
                && app.network.connection.is_up();
            if looking {
                let step = match &row {
                    Some(row) => Step::Photo(id, name, row.clone()),
                    None => Step::Lookup(id, name),
                };
                app.jobs.run(&format!("artist:{id}"), move |_| {
                    look_up(app, lookup(), step);
                    Ok(())
                });
            }
            let facts = row.as_ref().and_then(|row| row.facts.as_deref());
            let facts = facts.and_then(|text| serde_json::from_str::<ArtistFacts>(text).ok());
            let lines = facts.map(|facts| {
                artists::card_lines(&facts, i18n::artist_card_strings_for(i18n::active()))
            });
            Ok(json!({
                "photo": row.is_some_and(|row| row.photo.is_some()),
                "lines": lines.unwrap_or_default(),
            }))
        }
        // As long as the list of artists is on the screen, one after another.
        "index" => {
            if !args.on("on") {
                app.jobs.stop("artists");
            } else if allowed && app.network.connection.is_up() {
                app.jobs.run("artists", move |progress| {
                    for step in artists::pending(app.library.repo()) {
                        if progress.is_stopped() || !look_up(app, lookup(), step) {
                            break;
                        }
                    }
                    Ok(())
                });
            }
            Ok(Value::Null)
        }
        _ => unknown("artist", action),
    }
}

/// `false` when there is no point in going on.
fn look_up(app: &App, lookup: &Lookup, step: Step) -> bool {
    let busy = || app.library.is_filling();
    match artists::run(lookup, app.library.repo(), &busy, step) {
        Indexed::Saved(_) => {
            events::changed("artist");
            true
        }
        Indexed::Skipped => true,
        Indexed::Offline | Indexed::Scanning => false,
    }
}

// Headphones.

fn pick_headphones(app: &App, action: &str, args: &Args) -> Answer {
    let s = equalizer_strings();
    let client = autoeq::Client::new();
    let entries = match app.desk.headphones.get() {
        Some(entries) => entries,
        None => {
            let index = client.index().map_err(|e| s.index_failed(&e.to_string()))?;
            app.desk.headphones.get_or_init(|| index)
        }
    };
    match action {
        "find" => {
            let query = args.maybe_text("query").unwrap_or_default().trim();
            let names = || {
                entries
                    .iter()
                    .enumerate()
                    .map(|(at, e)| (at, e.name.clone()))
            };
            let mut found: Vec<usize> = if query.is_empty() {
                names().map(|(at, _)| at).collect()
            } else {
                fuzzy_sorted(&mut Matcher::new(Config::DEFAULT), query, names())
            };
            found.truncate(HEADPHONES_SHOWN);
            // Several people measured the same headphones: the best measurement first.
            let mut place: HashMap<&str, usize> = HashMap::new();
            for &at in &found {
                let next = place.len();
                place.entry(&entries[at].name).or_insert(next);
            }
            found.sort_by_key(|&at| {
                let entry = &entries[at];
                (place[entry.name.as_str()], headphones::rank(&entry.source))
            });
            Ok(found
                .iter()
                .map(|&at| {
                    let entry = &entries[at];
                    let source = match &entry.rig {
                        Some(rig) => format!("{} · {rig}", entry.source),
                        None => entry.source.clone(),
                    };
                    json!([at, entry.name, source])
                })
                .collect())
        }
        "load" => {
            let entry = entries.get(args.index("at")?).ok_or("no such headphones")?;
            let cached = headphones::cache_file(entry);
            headphones::load_profile(&client, entry, cached.as_deref())
                .map(|bands| json!(bands))
                .map_err(|error| s.profile_failed(&entry.name, &error))
        }
        _ => unknown("headphones", action),
    }
}
