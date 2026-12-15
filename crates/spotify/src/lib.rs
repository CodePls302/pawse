mod auth;
mod http;
mod model;
mod session;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use server_http::Transport;

use http::{API_BASE, NEXT_PREFIX, Reply, check_status, encode, read_json, send, send_gated};
use model::{Me, Page, PlaylistEntry, RawPlaylist, SavedAlbum, SavedTrack};
use session::{Session, Tokens};

pub use auth::{PendingLogin, begin_login};

pub const REDIRECT_PORT: u16 = 43819;
pub const REDIRECT_URI: &str = "http://127.0.0.1:43819/callback";
pub const SCOPES: &str =
    "user-library-read user-library-modify playlist-read-private playlist-read-collaborative";
pub const DASHBOARD_URL: &str = "https://developer.spotify.com/dashboard";

const MAX_PAGES: usize = 10_000;
const PAGE_WORKERS: usize = 4;
const MAX_IMAGE_BYTES: u64 = 16 * 1024 * 1024;
const IMAGE_HOST: &str = "i.scdn.co";
const IMAGE_DOMAIN: &str = ".spotifycdn.com";
const NOT_REGISTERED: &str = "this Spotify account may not be added under User Management in \
                              your app on the Spotify developer dashboard";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub client_id: String,
    pub user_id: String,
    pub token_file: PathBuf,
}

#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("Spotify unreachable: {0}")]
    Transient(String),
    #[error("the Spotify sign-in expired or was revoked")]
    Auth,
    #[error("not allowed: {0}")]
    Forbidden(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("{0}")]
    Server(String),
}

#[derive(Clone)]
pub struct Account {
    pub user_id: String,
    pub display_name: String,
    tokens: Tokens,
}

impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Account")
            .field("user_id", &self.user_id)
            .field("display_name", &self.display_name)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Track {
    pub id: String,
    pub name: String,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub album_id: Option<String>,
    pub album_artists: Vec<String>,
    pub image_url: Option<String>,
    pub duration_ms: Option<u64>,
    pub track_number: Option<u32>,
    pub disc_number: Option<u32>,
    pub year: Option<i32>,
    pub isrc: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub owner_id: Option<String>,
    pub collaborative: bool,
}

pub fn save_account(account: &Account, token_file: &Path) -> Result<(), Error> {
    session::install(token_file, &account.tokens)
}

pub fn forget(token_file: &Path) {
    session::forget(token_file);
}

pub(crate) fn me(transport: &Transport, access_token: &str) -> Result<(String, String), Error> {
    let bearer = format!("Bearer {access_token}");
    let url = format!("{API_BASE}/me");
    let response = send(transport, |agent| {
        agent
            .get(url.as_str())
            .header("Authorization", &bearer)
            .call()
    })?;
    let me: Me = read_json(account_status(response)?, "me")?;
    let id = me
        .id
        .ok_or_else(|| Error::Server("me: reply without an id".into()))?;
    let name = me
        .display_name
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| id.clone());
    Ok((id, name))
}

fn account_status(response: Reply) -> Result<Reply, Error> {
    check_status(response, "me").map_err(|error| match error {
        Error::Forbidden(detail) => Error::Forbidden(format!("{detail} ({NOT_REGISTERED})")),
        other => other,
    })
}

#[derive(Clone, Copy)]
enum Method {
    Get,
    Put,
    Delete,
}

pub struct Client {
    session: Arc<Session>,
    client_id: String,
    user_id: String,
}

impl Client {
    pub fn new(config: &Config) -> Self {
        Self {
            session: session::session(&config.token_file),
            client_id: config.client_id.trim().to_string(),
            user_id: config.user_id.clone(),
        }
    }

    pub fn ping(&self) -> Result<(), Error> {
        let response = self.call(Method::Get, &format!("{API_BASE}/me"), &[])?;
        let me: Me = read_json(account_status(response)?, "me")?;
        if me.id.as_deref() != Some(self.user_id.as_str()) {
            log::warn!("spotify: signed in as another account than the one configured");
            return Err(Error::Auth);
        }
        Ok(())
    }

    pub fn liked_tracks(&self) -> Result<Vec<Track>, Error> {
        let items: Vec<SavedTrack> = self.paged(
            &format!("{API_BASE}/me/tracks"),
            &[("limit", "50")],
            "liked songs",
        )?;
        Ok(items
            .into_iter()
            .filter_map(|saved| saved.track?.into_track(None))
            .collect())
    }

    pub fn playlists(&self) -> Result<Vec<Playlist>, Error> {
        let items: Vec<RawPlaylist> = self.paged(
            &format!("{API_BASE}/me/playlists"),
            &[("limit", "50")],
            "playlists",
        )?;
        Ok(items
            .into_iter()
            .filter_map(RawPlaylist::into_playlist)
            .collect())
    }

    pub fn playlist_tracks(&self, playlist_id: &str) -> Result<Vec<Track>, Error> {
        let url = format!("{API_BASE}/playlists/{}/items", encode(playlist_id));
        let what = format!("playlist {playlist_id}");
        let items: Vec<PlaylistEntry> = self.paged(&url, &[("limit", "100")], &what).map_err(
            |error| match error {
                Error::Forbidden(_) => Error::Forbidden(format!(
                    "{what}: Spotify only lists the items of playlists you own or collaborate on"
                )),
                other => other,
            },
        )?;
        Ok(items
            .into_iter()
            .filter_map(PlaylistEntry::into_track)
            .collect())
    }

    pub fn saved_album_tracks(&self) -> Result<Vec<Track>, Error> {
        let albums: Vec<SavedAlbum> = self.paged(
            &format!("{API_BASE}/me/albums"),
            &[("limit", "50")],
            "saved albums",
        )?;
        let mut parts: Vec<_> = albums
            .into_iter()
            .filter_map(SavedAlbum::into_parts)
            .collect();
        let multi: Vec<usize> = parts
            .iter()
            .enumerate()
            .filter_map(|(ix, (_, _, next))| next.is_some().then_some(ix))
            .collect();
        if multi.len() <= 1 {
            let mut tracks = Vec::new();
            for (album, mut raw, next) in parts {
                let what = format!("album {}", album.id.as_deref().unwrap_or("?"));
                self.follow(next, &mut raw, &what)?;
                tracks.extend(raw.into_iter().filter_map(|t| t.into_track(Some(&album))));
            }
            return Ok(tracks);
        }
        let extra = self.fetch_indexed(multi.len(), |slot| {
            let ix = multi[slot];
            let (album, _, next) = &parts[ix];
            let what = format!("album {}", album.id.as_deref().unwrap_or("?"));
            let mut tail = Vec::new();
            self.follow(next.clone(), &mut tail, &what)?;
            Ok(tail)
        })?;
        for (ix, mut tail) in multi.into_iter().zip(extra) {
            parts[ix].1.append(&mut tail);
        }
        let mut tracks = Vec::new();
        for (album, raw, _) in parts {
            tracks.extend(raw.into_iter().filter_map(|t| t.into_track(Some(&album))));
        }
        Ok(tracks)
    }

    pub fn set_saved(&self, track_id: &str, saved: bool) -> Result<(), Error> {
        if track_id.is_empty() || !track_id.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(Error::Server(format!("not a Spotify track id: {track_id}")));
        }
        let uri = format!("spotify:track:{track_id}");
        let method = if saved { Method::Put } else { Method::Delete };
        let response = self.call(method, &format!("{API_BASE}/me/library"), &[("uris", &uri)])?;
        check_status(response, "library").map(|_| ())
    }

    pub fn image(&self, url: &str) -> Result<Vec<u8>, Error> {
        if !allowed_image(url) {
            return Err(Error::Server("not a Spotify image address".into()));
        }
        let response = send(&self.session.transport, |agent| agent.get(url).call())?;
        let response = check_status(response, "image")?;
        let bytes = server_http::read_capped(response.into_body(), MAX_IMAGE_BYTES + 1)
            .map_err(|e| Error::Transient(e.to_string()))?;
        if bytes.len() as u64 > MAX_IMAGE_BYTES {
            return Err(Error::Server("image: too large".into()));
        }
        Ok(bytes)
    }

    fn paged<T: for<'de> serde::Deserialize<'de> + Send>(
        &self,
        url: &str,
        query: &[(&str, &str)],
        what: &str,
    ) -> Result<Vec<T>, Error> {
        let page: Page<T> = self.json(url, query, what)?;
        let mut items = page.items;
        let Some(next) = page.next else {
            return Ok(items);
        };
        if let Some((limit, offsets)) = remaining_offsets(&next, page.total, page.limit) {
            if offsets.len() > MAX_PAGES {
                return Err(Error::Server(format!("{what}: did not finish paging")));
            }
            let limit_text = limit.to_string();
            let pages = self.fetch_indexed(offsets.len(), |ix| {
                let offset_text = offsets[ix].to_string();
                let mut page_query: Vec<(&str, &str)> = query
                    .iter()
                    .copied()
                    .filter(|(k, _)| *k != "offset" && *k != "limit")
                    .collect();
                page_query.push(("limit", &limit_text));
                page_query.push(("offset", &offset_text));
                let next_page: Page<T> = self.json(url, &page_query, what)?;
                Ok(next_page.items)
            })?;
            for mut page_items in pages {
                items.append(&mut page_items);
            }
            return Ok(items);
        }
        self.follow(Some(next), &mut items, what)?;
        Ok(items)
    }

    fn fetch_indexed<T: Send>(
        &self,
        count: usize,
        work: impl Fn(usize) -> Result<T, Error> + Sync,
    ) -> Result<Vec<T>, Error> {
        let workers = PAGE_WORKERS.min(count).max(1);
        let next = AtomicUsize::new(0);
        let stop = AtomicBool::new(false);
        let slots: Mutex<Vec<Option<T>>> = Mutex::new((0..count).map(|_| None).collect());
        let first_error: Mutex<Option<Error>> = Mutex::new(None);
        std::thread::scope(|scope| {
            for _ in 0..workers {
                let (next, stop, slots, first_error, work) =
                    (&next, &stop, &slots, &first_error, &work);
                scope.spawn(move || {
                    while !stop.load(Ordering::Acquire) {
                        let ix = next.fetch_add(1, Ordering::Relaxed);
                        if ix >= count {
                            break;
                        }
                        match work(ix) {
                            Ok(value) => {
                                slots.lock().unwrap_or_else(|e| e.into_inner())[ix] = Some(value);
                            }
                            Err(error) => {
                                stop.store(true, Ordering::Release);
                                let mut slot =
                                    first_error.lock().unwrap_or_else(|e| e.into_inner());
                                if slot.is_none() {
                                    *slot = Some(error);
                                }
                                break;
                            }
                        }
                    }
                });
            }
        });
        if let Some(error) = first_error.into_inner().unwrap_or_else(|e| e.into_inner()) {
            return Err(error);
        }
        Ok(slots
            .into_inner()
            .unwrap_or_else(|e| e.into_inner())
            .into_iter()
            .flatten()
            .collect())
    }

    fn follow<T: for<'de> serde::Deserialize<'de>>(
        &self,
        mut next: Option<String>,
        items: &mut Vec<T>,
        what: &str,
    ) -> Result<(), Error> {
        for _ in 0..MAX_PAGES {
            let Some(url) = next.take() else {
                return Ok(());
            };
            if !url.starts_with(NEXT_PREFIX) {
                return Err(Error::Server(format!("{what}: unexpected next page link")));
            }
            let page: Page<T> = self.json(&url, &[], what)?;
            items.extend(page.items);
            next = page.next;
        }
        Err(Error::Server(format!("{what}: did not finish paging")))
    }

    fn json<T: for<'de> serde::Deserialize<'de>>(
        &self,
        url: &str,
        query: &[(&str, &str)],
        what: &str,
    ) -> Result<T, Error> {
        let response = self.call(Method::Get, url, query)?;
        read_json(check_status(response, what)?, what)
    }

    fn call(&self, method: Method, url: &str, query: &[(&str, &str)]) -> Result<Reply, Error> {
        let mut token = self
            .session
            .access_token(&self.client_id, &self.user_id, None)?;
        let mut refreshed = false;
        loop {
            let bearer = format!("Bearer {token}");
            let response = send_gated(
                &self.session.transport,
                Some(&self.session.rate_gate),
                |agent| match method {
                    Method::Get => {
                        let mut request = agent.get(url).header("Authorization", &bearer);
                        for (key, value) in query {
                            request = request.query(*key, *value);
                        }
                        request.call()
                    }
                    Method::Delete => {
                        let mut request = agent.delete(url).header("Authorization", &bearer);
                        for (key, value) in query {
                            request = request.query(*key, *value);
                        }
                        request.call()
                    }
                    Method::Put => {
                        let mut request = agent.put(url).header("Authorization", &bearer);
                        for (key, value) in query {
                            request = request.query(*key, *value);
                        }
                        request.send_empty()
                    }
                },
            )?;
            if response.status().as_u16() == 401 && !refreshed {
                refreshed = true;
                token = self
                    .session
                    .access_token(&self.client_id, &self.user_id, Some(&token))?;
                continue;
            }
            return Ok(response);
        }
    }
}

pub(crate) fn remaining_offsets(
    next_url: &str,
    total: Option<u64>,
    limit: Option<u64>,
) -> Option<(usize, Vec<usize>)> {
    if !next_url.starts_with(NEXT_PREFIX) || !next_url.contains("offset=") {
        return None;
    }
    let total = usize::try_from(total?).ok()?;
    let limit = usize::try_from(limit?).ok()?;
    if limit == 0 || total <= limit {
        return None;
    }
    let mut offsets = Vec::new();
    let mut offset = limit;
    while offset < total {
        offsets.push(offset);
        offset = offset.checked_add(limit)?;
    }
    (offsets.len() >= 2).then_some((limit, offsets))
}

pub(crate) fn allowed_image(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if host.contains(['@', ':']) {
        return false;
    }
    host == IMAGE_HOST
        || host
            .strip_suffix(IMAGE_DOMAIN)
            .is_some_and(|sub| !sub.is_empty() && !sub.ends_with('.'))
}

#[cfg(test)]
mod tests;
