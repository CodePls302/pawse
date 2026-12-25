use std::collections::HashSet;
use std::io::Read;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use server_http::{Status, Transport};

mod cookies;
#[cfg(feature = "yt-dlp")]
mod fallback;
mod parse;
mod streams;
#[cfg(feature = "yt-dlp")]
mod ytdlp;

pub use cookies::Jar;
pub use server_http::RangeBody;
#[cfg(not(feature = "yt-dlp"))]
pub use streams::NO_DIRECT_STREAM;
pub use streams::{Stream, Streams, streams};
#[cfg(feature = "yt-dlp")]
pub use ytdlp::{Browser, Tool};

const ORIGIN: &str = "https://music.youtube.com";
const API: &str = "https://music.youtube.com/youtubei/v1";
const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const LIKED: &str = "VLLM";
const LIBRARY_SONGS: &str = "FEmusic_liked_videos";
const LIBRARY_PLAYLISTS: &str = "FEmusic_liked_playlists";
const SONGS_FILTER: &str = "EgWKAQIIAWoKEAkQBRAKEAMQBA==";
const MAX_PAGES: usize = 500;
const MAX_RESPONSE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_COVER_BYTES: u64 = 16 * 1024 * 1024;
const COVER_HOSTS: [&str; 4] = [
    "lh3.googleusercontent.com",
    "yt3.googleusercontent.com",
    "i.ytimg.com",
    "yt3.ggpht.com",
];
pub const LIBRARY_URL: &str = "https://music.youtube.com/library";

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Config {
    pub cookie: String,
    /// Google multi-login session index sent in `X-Goog-AuthUser` (0 = primary).
    pub auth_user: u32,
    /// Brand Account / delegated channel ID sent in `X-Goog-PageId` and `context.user.onBehalfOfUser`.
    pub page_id: Option<String>,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("signed_in", &Jar::parse(&self.cookie).signed_in())
            .field("auth_user", &self.auth_user)
            .field("has_page_id", &self.page_id.is_some())
            .finish()
    }
}

#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("YouTube Music unreachable: {0}")]
    Transient(String),
    #[error("not signed in to YouTube Music")]
    Auth,
    #[error("not found: {0}")]
    NotFound(String),
    #[error("{0}")]
    Server(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Track {
    pub video_id: String,
    pub title: String,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub album_id: Option<String>,
    pub duration_ms: Option<u64>,
    pub thumbnail: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Playlist {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Account {
    pub name: String,
    pub handle: Option<String>,
    pub byline: Option<String>,
    pub auth_user: u32,
    pub page_id: Option<String>,
}

impl Account {
    /// Show both the channel and its Google account when the switcher provides them.
    pub fn label(&self) -> String {
        let handle = self
            .handle
            .as_deref()
            .filter(|s| !s.is_empty() && *s != self.name);
        let detail = self.byline.as_deref().filter(|s| {
            !s.is_empty()
                && *s != self.name
                && (handle.is_none() || s.contains('@'))
                && Some(*s) != handle
        });
        match (handle, detail) {
            (Some(handle), Some(detail)) => format!("{} ({handle} · {detail})", self.name),
            (Some(detail), None) | (None, Some(detail)) => format!("{} ({detail})", self.name),
            (None, None) => self.name.clone(),
        }
    }

    /// A session index can silently fall back to the primary account.
    pub fn matches_identity(&self, other: &Self) -> bool {
        if let (Some(a), Some(b)) = (&self.handle, &other.handle) {
            return a.eq_ignore_ascii_case(b);
        }
        self.name == other.name
            && match (&self.byline, &other.byline) {
                (Some(a), Some(b)) if a.contains('@') && b.contains('@') => {
                    a.eq_ignore_ascii_case(b)
                }
                _ => true,
            }
    }
}

pub struct Client {
    jar: Jar,
    auth_user: u32,
    page_id: Option<String>,
    transport: Transport,
}

const MAX_AUTH_USER_PROBE: u32 = 5;

impl Client {
    pub fn new(config: &Config) -> Self {
        Self {
            jar: Jar::parse(&config.cookie),
            auth_user: config.auth_user,
            page_id: config
                .page_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            transport: Transport::new(),
        }
    }

    pub fn anonymous() -> Self {
        Self::new(&Config::default())
    }

    pub fn jar(&self) -> &Jar {
        &self.jar
    }

    pub fn account(&self) -> Result<Account, Error> {
        self.account_for(self.auth_user, self.page_id.as_deref())
    }

    /// Look up the switcher separately from the currently active account.
    pub fn accounts(&self) -> Result<Vec<Account>, Error> {
        let primary = self.account_for(0, None)?;
        let mut found = self.switcher(0);
        if !found.iter().any(|account| account.auth_user > 0) {
            found.extend(self.browser_switcher());
        }
        Ok(discover_accounts(
            primary,
            found,
            |idx| self.account_for(idx, None),
            |idx| self.switcher(idx),
        ))
    }

    fn switcher(&self, auth_user: u32) -> Vec<Account> {
        self.post_for(
            auth_user,
            None,
            "account/accounts_list",
            "",
            switcher_request(now_secs()),
        )
        .map(|response| parse::accounts_list(&response, auth_user))
        .unwrap_or_default()
    }

    // Some sessions expose other Google sign-ins only in the browser menu.
    // Keep this optional lookup on the same origin and never follow redirects.
    fn browser_switcher(&self) -> Vec<Account> {
        let response = self.transport.call(|agent| {
            agent
                .get("https://music.youtube.com/getAccountSwitcherEndpoint")
                .header("User-Agent", USER_AGENT)
                .header("Referer", "https://music.youtube.com/")
                .header("Cookie", self.jar.header())
                .config()
                .max_redirects(0)
                .timeout_global(Some(std::time::Duration::from_secs(5)))
                .build()
                .call()
        });
        let Ok(response) = response else {
            return Vec::new();
        };
        if !response.status().is_success() {
            return Vec::new();
        }
        let Ok(bytes) = server_http::read_capped(response.into_body(), 2 * 1024 * 1024) else {
            return Vec::new();
        };
        parse::browser_switcher(&bytes)
    }

    fn account_for(&self, auth_user: u32, page_id: Option<&str>) -> Result<Account, Error> {
        if !self.jar.signed_in() {
            return Err(Error::Auth);
        }
        let response = self.post_for(auth_user, page_id, "account/account_menu", "", json!({}))?;
        let mut account = parse::account(&response).ok_or(Error::Auth)?;
        account.auth_user = auth_user;
        account.page_id = page_id.map(str::to_string);
        Ok(account)
    }

    pub fn ping(&self) -> Result<(), Error> {
        self.account().map(|_| ())
    }

    pub fn liked_songs(&self) -> Result<Vec<Track>, Error> {
        self.signed_in_tracks(LIKED)
    }

    pub fn library_songs(&self) -> Result<Vec<Track>, Error> {
        self.signed_in_tracks(LIBRARY_SONGS)
    }

    pub fn library_playlists(&self) -> Result<Vec<Playlist>, Error> {
        let first = self.browse(LIBRARY_PLAYLISTS)?;
        self.require_login(&first)?;
        let mut page = parse::playlists_page(&first);
        let mut playlists = Vec::new();
        let mut seen = HashSet::new();
        let mut tokens = HashSet::new();
        loop {
            for playlist in page.items {
                if seen.insert(playlist.id.clone()) {
                    playlists.push(playlist);
                }
            }
            let Some(next) = page.next else {
                return Ok(playlists);
            };
            page = parse::playlists_page(&self.next_page(&next, &mut tokens)?);
            if !page.found {
                return Err(incomplete());
            }
        }
    }

    pub fn playlist_tracks(&self, playlist_id: &str) -> Result<Vec<Track>, Error> {
        if playlist_id.is_empty() || !playlist_id.bytes().all(is_id_byte) {
            return Err(Error::NotFound(format!("playlist {playlist_id}")));
        }
        let first = self.browse(&format!("VL{playlist_id}"))?;
        let tracks = self.all_tracks(&first)?;
        if tracks.is_empty() && first.get("contents").is_none() {
            return Err(Error::NotFound(format!("playlist {playlist_id}")));
        }
        Ok(tracks)
    }

    pub fn search_songs(&self, query: &str) -> Result<Vec<Track>, Error> {
        let response = self.post("search", json!({ "query": query, "params": SONGS_FILTER }))?;
        Ok(parse::search_tracks(&response))
    }

    pub fn search(&self, query: &str) -> Result<Vec<Track>, Error> {
        let response = self.post("search", json!({ "query": query }))?;
        Ok(parse::search_tracks(&response))
    }

    pub fn set_liked(&self, video_id: &str, liked: bool) -> Result<(), Error> {
        if !parse::is_video_id(video_id) {
            return Err(Error::NotFound(format!("video {video_id}")));
        }
        if !self.jar.signed_in() {
            return Err(Error::Auth);
        }
        let endpoint = if liked {
            "like/like"
        } else {
            "like/removelike"
        };
        self.post(endpoint, json!({ "target": { "videoId": video_id } }))
            .map(|_| ())
    }

    pub fn cover(&self, url: &str, max_size: u32) -> Result<Vec<u8>, Error> {
        let url = cover_url(url, max_size)
            .ok_or_else(|| Error::NotFound(format!("not a cover address: {url}")))?;
        let response = self
            .transport
            .call(|agent| agent.get(&url).header("User-Agent", USER_AGENT).call())
            .map_err(transport_error)?;
        match server_http::classify(response.status().as_u16()) {
            Status::Success => server_http::read_capped(response.into_body(), MAX_COVER_BYTES)
                .map_err(|e| Error::Transient(e.to_string())),
            Status::Transient => Err(Error::Transient(format!("HTTP {}", response.status()))),
            _ => Err(Error::NotFound(format!("cover HTTP {}", response.status()))),
        }
    }

    fn signed_in_tracks(&self, browse_id: &str) -> Result<Vec<Track>, Error> {
        if !self.jar.signed_in() {
            return Err(Error::Auth);
        }
        let first = self.browse(browse_id)?;
        self.require_login(&first)?;
        self.all_tracks(&first)
    }

    fn require_login(&self, response: &Value) -> Result<(), Error> {
        match parse::logged_in(response) {
            Some(false) => Err(Error::Auth),
            _ => Ok(()),
        }
    }

    fn all_tracks(&self, first: &Value) -> Result<Vec<Track>, Error> {
        let mut page = parse::tracks_page(first);
        let mut tracks = Vec::new();
        let mut tokens = HashSet::new();
        loop {
            tracks.append(&mut page.items);
            let Some(next) = page.next else {
                return Ok(tracks);
            };
            page = parse::tracks_page(&self.next_page(&next, &mut tokens)?);
            if !page.found {
                return Err(incomplete());
            }
        }
    }

    fn next_page(
        &self,
        next: &parse::Continuation,
        tokens: &mut HashSet<parse::Continuation>,
    ) -> Result<Value, Error> {
        if tokens.len() >= MAX_PAGES || !tokens.insert(next.clone()) {
            return Err(incomplete());
        }
        let response = self.continue_browse(next)?;
        if self.jar.signed_in() {
            self.require_login(&response)?;
        }
        Ok(response)
    }

    fn browse(&self, browse_id: &str) -> Result<Value, Error> {
        self.post("browse", json!({ "browseId": browse_id }))
    }

    fn continue_browse(&self, next: &parse::Continuation) -> Result<Value, Error> {
        match next {
            parse::Continuation::Command(token) => {
                self.post("browse", json!({ "continuation": token }))
            }
            parse::Continuation::Legacy(token) => {
                let token = percent_encode(token);
                self.post_query(
                    "browse",
                    &format!("ctoken={token}&continuation={token}&type=next"),
                    json!({}),
                )
            }
        }
    }

    fn post(&self, endpoint: &str, body: Value) -> Result<Value, Error> {
        self.post_query(endpoint, "", body)
    }

    fn post_query(&self, endpoint: &str, query: &str, body: Value) -> Result<Value, Error> {
        self.post_for(
            self.auth_user,
            self.page_id.as_deref(),
            endpoint,
            query,
            body,
        )
    }

    fn post_for(
        &self,
        auth_user: u32,
        page_id: Option<&str>,
        endpoint: &str,
        query: &str,
        mut body: Value,
    ) -> Result<Value, Error> {
        if body.get("context").is_none() {
            body["context"] = context(now_secs(), page_id);
        }
        let separator = if query.is_empty() { "" } else { "&" };
        let url = format!("{API}/{endpoint}?prettyPrint=false{separator}{query}");
        let payload = body.to_string();
        let cookie = self.jar.header();
        let authorization = self.jar.authorization(ORIGIN, now_secs());
        let auth_user_header = auth_user.to_string();
        let response = self
            .transport
            .call(|agent| {
                let mut request = agent
                    .post(&url)
                    .header("Content-Type", "application/json")
                    .header("Origin", ORIGIN)
                    .header("X-Origin", ORIGIN)
                    .header("Referer", "https://music.youtube.com/")
                    .header("User-Agent", USER_AGENT);
                if !cookie.is_empty() {
                    request = request
                        .header("Cookie", &cookie)
                        .header("X-Goog-AuthUser", &auth_user_header);
                    if let Some(page_id) = page_id.filter(|s| !s.is_empty()) {
                        request = request.header("X-Goog-PageId", page_id);
                    }
                }
                if let Some(authorization) = &authorization {
                    request = request.header("Authorization", authorization);
                }
                request.send(payload.as_bytes())
            })
            .map_err(transport_error)?;
        let status = response.status().as_u16();
        let mut text = String::new();
        response
            .into_body()
            .into_reader()
            .take(MAX_RESPONSE_BYTES)
            .read_to_string(&mut text)
            .map_err(|e| Error::Transient(e.to_string()))?;
        match server_http::classify(status) {
            Status::Success => {
                serde_json::from_str(&text).map_err(|e| Error::Server(format!("bad response: {e}")))
            }
            Status::Auth => Err(Error::Auth),
            Status::Transient => Err(Error::Transient(format!("HTTP {status}"))),
            Status::Failed if status == 408 || status == 429 => {
                Err(Error::Transient(format!("HTTP {status}")))
            }
            Status::Failed if status == 404 => Err(Error::NotFound(endpoint.to_string())),
            Status::Failed => Err(Error::Server(format!(
                "HTTP {status}: {}",
                api_message(&text).unwrap_or_default()
            ))),
        }
    }
}

fn switcher_request(now: u64) -> Value {
    // The default request describes the active channel only. The full switcher
    // is a WEB feature, separate from WEB_REMIX library and account-menu calls.
    let mut ctx = context(now, None);
    ctx["client"]["clientName"] = json!("WEB");
    ctx["client"]["clientVersion"] = json!(client_version(now).replacen("1.", "2.", 1));
    json!({
        "context": ctx,
        "requestType": "ACCOUNTS_LIST_REQUEST_TYPE_CHANNEL_SWITCHER",
        "callCircumstance": "SWITCHING_USERS_FULL"
    })
}

fn discover_accounts(
    primary: Account,
    mut found: Vec<Account>,
    mut menu: impl FnMut(u32) -> Result<Account, Error>,
    mut switcher: impl FnMut(u32) -> Vec<Account>,
) -> Vec<Account> {
    if !found
        .iter()
        .any(|a| a.auth_user == 0 && a.matches_identity(&primary))
    {
        found.insert(0, primary.clone());
    }
    if !found.iter().any(|a| a.auth_user > 0) {
        let mut personal = vec![primary];
        let mut misses = 0;
        for idx in 1..=MAX_AUTH_USER_PROBE {
            let extra = match menu(idx) {
                Ok(extra) if !personal.iter().any(|a| a.matches_identity(&extra)) => extra,
                Ok(_) | Err(Error::Auth | Error::NotFound(_)) => {
                    // A signed-out slot or a fallback to the primary can precede
                    // a valid account. Allow one gap without scanning indefinitely.
                    misses += 1;
                    if misses == 2 {
                        break;
                    }
                    continue;
                }
                Err(_) => break,
            };
            misses = 0;
            for seen in &mut found {
                if seen.auth_user == 0 && seen.page_id.is_none() && seen.matches_identity(&extra) {
                    seen.auth_user = idx;
                }
            }
            personal.push(extra.clone());
            found.push(extra);
            found.extend(switcher(idx));
        }
    }
    dedup_accounts(found)
}

fn dedup_accounts(accounts: Vec<Account>) -> Vec<Account> {
    let mut unique: Vec<Account> = Vec::new();
    for account in accounts {
        if let Some(existing) = unique.iter_mut().find(|seen| {
            seen.auth_user == account.auth_user
                && seen.page_id == account.page_id
                && seen.matches_identity(&account)
        }) {
            if existing.handle.is_none() && account.handle.is_some() {
                existing.handle = account.handle;
            }
            if existing.byline.is_none() && account.byline.is_some() {
                existing.byline = account.byline;
            }
        } else {
            unique.push(account);
        }
    }
    unique
}

fn context(now: u64, page_id: Option<&str>) -> Value {
    let user = match page_id.filter(|s| !s.is_empty()) {
        Some(id) => json!({ "onBehalfOfUser": id }),
        None => json!({}),
    };
    json!({
        "client": {
            "clientName": "WEB_REMIX",
            "clientVersion": client_version(now),
            "hl": "en",
            "gl": "US",
        },
        "user": user,
    })
}

pub fn client_version(now_secs: u64) -> String {
    let (year, month, day) = civil_date(now_secs / 86_400);
    format!("1.{year:04}{month:02}{day:02}.01.00")
}

fn civil_date(days: u64) -> (i64, u32, u32) {
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

fn api_message(text: &str) -> Option<String> {
    let value: Value = serde_json::from_str(text).ok()?;
    Some(value.get("error")?.get("message")?.as_str()?.to_string())
}

pub fn cover_url(url: &str, max_size: u32) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let host = rest.split('/').next()?;
    if !COVER_HOSTS.contains(&host) {
        return None;
    }
    if host.ends_with("googleusercontent.com") || host.ends_with("ggpht.com") {
        let size = max_size.clamp(60, 1200);
        let base = match url.rfind('=') {
            Some(at) if !url[at..].contains('/') => &url[..at],
            _ => url,
        };
        return Some(format!("{base}=w{size}-h{size}-l90-rj"));
    }
    Some(url.to_string())
}

fn incomplete() -> Error {
    Error::Transient("YouTube Music sent an incomplete listing".into())
}

fn transport_error(error: ureq::Error) -> Error {
    Error::Transient(server_http::redact(&error.to_string()))
}

fn is_id_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'
}

fn percent_encode(text: &str) -> String {
    text.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

pub(crate) fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

#[cfg(test)]
mod tests;
