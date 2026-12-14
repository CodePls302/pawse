use std::collections::HashMap;
use std::ffi::OsString;
use std::io::Read;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use server_http::Transport;

use crate::ytdlp::{Tool, last_error};
use crate::{Error, Jar, RangeBody, now_secs, parse};

const FORMATS: &str = "141/140/bestaudio[ext=m4a]";
const EXTENSION: &str = "m4a";
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(60);
const EXPIRY_MARGIN_SECS: u64 = 10 * 60;
const DEFAULT_LIFETIME_SECS: u64 = 4 * 60 * 60;
const MAX_CACHED: usize = 256;
const MAX_SESSIONS: usize = 16;
const SESSION_TTL: Duration = Duration::from_secs(30 * 60);
const MAX_BOOTSTRAP_BYTES: u64 = 4 * 1024 * 1024;
const MAX_PLAYER_BYTES: u64 = 8 * 1024 * 1024;
const MAX_AVAILABILITY_WAIT_SECS: u64 = 20;

const YT_ORIGIN: &str = "https://www.youtube.com";
const YT_BOOTSTRAP_URL: &str = "https://www.youtube.com/";
const YT_PLAYER_URL: &str = "https://www.youtube.com/youtubei/v1/player?prettyPrint=false";
const BOOTSTRAP_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const VISIONOS_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";
const VISIONOS_CLIENT_ID: &str = "101";
const VISIONOS_CLIENT_VERSION: &str = "1.02";

const WARM_UP: [Duration; 6] = [
    Duration::from_millis(500),
    Duration::from_millis(750),
    Duration::from_secs(1),
    Duration::from_millis(1500),
    Duration::from_secs(2),
    Duration::from_secs(3),
];
const UNAVAILABLE: [&str; 7] = [
    "Video unavailable",
    "This video is not available",
    "Private video",
    "has been removed",
    "This video has been removed",
    "not available in your country",
    "who has blocked it",
];
const NETWORK: [&str; 5] = [
    "Unable to download",
    "timed out",
    "getaddrinfo",
    "Connection reset",
    "Temporary failure",
];

#[derive(Clone, PartialEq, Eq)]
pub struct Stream {
    pub url: String,
    pub extension: String,
    pub size: Option<u64>,
    pub bitrate_kbps: Option<u32>,
    pub headers: Vec<(String, String)>,
    pub expires_at: u64,
    pub available_at: Option<u64>,
    pub(crate) direct: bool,
}

impl std::fmt::Debug for Stream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stream")
            .field("extension", &self.extension)
            .field("size", &self.size)
            .field("bitrate_kbps", &self.bitrate_kbps)
            .field("expires_at", &self.expires_at)
            .field("available_at", &self.available_at)
            .field("direct", &self.direct)
            .finish_non_exhaustive()
    }
}

impl Stream {
    fn fresh(&self) -> bool {
        now_secs() + EXPIRY_MARGIN_SECS < self.expires_at
    }
}

#[derive(Clone)]
struct VisitorSession {
    visitor_data: String,
    cookies: Vec<(String, String)>,
    fetched_at: Instant,
}

impl VisitorSession {
    fn fresh(&self) -> bool {
        self.fetched_at.elapsed() < SESSION_TTL
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum DirectOutcome {
    Ready(Stream),
    Unavailable(String),
    Fallback(String),
}

type Slot = Arc<Mutex<Option<Stream>>>;
type SessionSlot = Arc<Mutex<Option<VisitorSession>>>;

pub struct Streams {
    tool: Arc<Tool>,
    slots: Mutex<HashMap<String, (Slot, Instant)>>,
    sessions: Mutex<HashMap<String, (SessionSlot, Instant)>>,
    transport: Transport,
}

pub fn streams() -> &'static Streams {
    static STREAMS: OnceLock<Streams> = OnceLock::new();
    STREAMS.get_or_init(|| {
        let tool = match dirs::data_dir() {
            Some(dir) => Tool::new(dir.join("pawse").join("tools").join("yt-dlp")),
            None => Tool::system_only(),
        };
        Streams::new(Arc::new(tool))
    })
}

impl Streams {
    pub fn new(tool: Arc<Tool>) -> Self {
        Self {
            tool,
            slots: Mutex::new(HashMap::new()),
            sessions: Mutex::new(HashMap::new()),
            transport: Transport::new(),
        }
    }

    pub fn tool(&self) -> &Arc<Tool> {
        &self.tool
    }

    pub fn prepare(&self) -> Result<(), Error> {
        self.prepare_for(&Jar::default())
    }

    pub fn prepare_for(&self, jar: &Jar) -> Result<(), Error> {
        if self.tool.installed().is_some() {
            self.tool.update_in_background();
        }
        self.session(jar).map(|_| ())
    }

    pub fn fetch_range(
        &self,
        video_id: &str,
        jar: &Jar,
        start: u64,
        end: Option<u64>,
    ) -> Result<RangeBody, Error> {
        let (stream, from_cache) = self.resolve_slot(video_id, jar, None, false)?;
        match self.range_for(&stream, start, end) {
            Err(Error::Auth) | Err(Error::NotFound(_)) => {
                if stream.direct {
                    self.invalidate_session(jar);
                    if from_cache {
                        let (fresh, _) =
                            self.resolve_slot(video_id, jar, Some(&stream.url), false)?;
                        match self.range_for(&fresh, start, end) {
                            Err(Error::Auth) | Err(Error::NotFound(_)) if fresh.direct => {
                                self.invalidate_session(jar);
                                let (fallback, _) =
                                    self.resolve_slot(video_id, jar, Some(&fresh.url), true)?;
                                return self
                                    .range_for(&fallback, start, end)
                                    .map_err(refused_stream);
                            }
                            other => return other.map_err(refused_stream),
                        }
                    }
                    let (fallback, _) =
                        self.resolve_slot(video_id, jar, Some(&stream.url), true)?;
                    return self
                        .range_for(&fallback, start, end)
                        .map_err(refused_stream);
                }
                let (fresh, _) = self.resolve_slot(video_id, jar, Some(&stream.url), true)?;
                self.range_for(&fresh, start, end).map_err(refused_stream)
            }
            other => other,
        }
    }

    fn range_for(&self, stream: &Stream, start: u64, end: Option<u64>) -> Result<RangeBody, Error> {
        if stream.available_at.is_some() {
            self.patient_range(stream, start, end)
        } else {
            self.get_range(stream, start, end)
        }
    }

    fn patient_range(
        &self,
        stream: &Stream,
        start: u64,
        end: Option<u64>,
    ) -> Result<RangeBody, Error> {
        if let Some(at) = stream.available_at {
            let now = now_secs();
            if at > now {
                std::thread::sleep(Duration::from_secs(
                    (at - now).min(MAX_AVAILABILITY_WAIT_SECS),
                ));
            }
        }
        let mut waits = WARM_UP.iter();
        loop {
            match self.get_range(stream, start, end) {
                Err(Error::Auth) => match waits.next() {
                    Some(wait) => std::thread::sleep(*wait),
                    None => return Err(Error::Auth),
                },
                other => return other,
            }
        }
    }

    pub fn stream(
        &self,
        video_id: &str,
        jar: &Jar,
        rejected: Option<&str>,
    ) -> Result<Stream, Error> {
        self.resolve_slot(video_id, jar, rejected, false)
            .map(|(stream, _)| stream)
    }

    fn resolve_slot(
        &self,
        video_id: &str,
        jar: &Jar,
        rejected: Option<&str>,
        force_ytdlp: bool,
    ) -> Result<(Stream, bool), Error> {
        if !parse::is_video_id(video_id) {
            return Err(Error::NotFound(format!("video {video_id}")));
        }
        let slot = self.slot(&format!("{video_id}:{}", jar.identity()));
        let mut cached = slot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(stream) = cached.as_ref().filter(|stream| {
            stream.fresh()
                && Some(stream.url.as_str()) != rejected
                && (!force_ytdlp || !stream.direct)
        }) {
            return Ok((stream.clone(), true));
        }
        let stream = if force_ytdlp {
            self.resolve_ytdlp(video_id, jar)?
        } else {
            self.resolve(video_id, jar)?
        };
        *cached = Some(stream.clone());
        Ok((stream, false))
    }

    fn slot(&self, key: &str) -> Slot {
        let mut slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = slots.get_mut(key) {
            entry.1 = Instant::now();
            return entry.0.clone();
        }
        while slots.len() >= MAX_CACHED {
            let idle = slots
                .iter()
                .filter(|(_, (slot, _))| Arc::strong_count(slot) == 1)
                .min_by_key(|(_, (_, used))| *used)
                .map(|(key, _)| key.clone());
            match idle {
                Some(key) => slots.remove(&key),
                None => break,
            };
        }
        let slot: Slot = Arc::new(Mutex::new(None));
        slots.insert(key.to_string(), (slot.clone(), Instant::now()));
        slot
    }

    fn session_slot(&self, identity: &str) -> SessionSlot {
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = sessions.get_mut(identity) {
            entry.1 = Instant::now();
            return entry.0.clone();
        }
        while sessions.len() >= MAX_SESSIONS {
            let idle = sessions
                .iter()
                .filter(|(_, (slot, _))| Arc::strong_count(slot) == 1)
                .min_by_key(|(_, (_, used))| *used)
                .map(|(key, _)| key.clone());
            match idle {
                Some(key) => sessions.remove(&key),
                None => break,
            };
        }
        let slot: SessionSlot = Arc::new(Mutex::new(None));
        sessions.insert(identity.to_string(), (slot.clone(), Instant::now()));
        slot
    }

    fn session(&self, jar: &Jar) -> Result<VisitorSession, Error> {
        let slot = self.session_slot(&jar.identity());
        let mut cached = slot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(session) = cached.as_ref().filter(|session| session.fresh()) {
            return Ok(session.clone());
        }
        let fresh = self.bootstrap_session(jar)?;
        *cached = Some(fresh.clone());
        Ok(fresh)
    }

    fn invalidate_session(&self, jar: &Jar) {
        let keys = [jar.identity(), "anonymous".to_string()];
        for key in keys {
            let slot = {
                let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
                sessions.get(&key).map(|(slot, _)| slot.clone())
            };
            if let Some(slot) = slot {
                *slot.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
        }
    }

    fn bootstrap_session(&self, jar: &Jar) -> Result<VisitorSession, Error> {
        let defaults = [
            ("PREF".to_string(), "hl=en&tz=UTC".to_string()),
            ("SOCS".to_string(), "CAI".to_string()),
        ];
        let cookie = jar.merged_header(&defaults);
        let response = self
            .transport
            .call(|agent| {
                agent
                    .get(YT_BOOTSTRAP_URL)
                    .header("User-Agent", BOOTSTRAP_UA)
                    .header("Accept-Language", "en-US,en;q=0.5")
                    .header("Cookie", &cookie)
                    .call()
            })
            .map_err(|e| Error::Transient(server_http::redact(&e.to_string())))?;
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(Error::Transient(format!("YouTube bootstrap HTTP {status}")));
        }
        let mut cookies = extract_set_cookies(response.headers());
        for (name, value) in defaults {
            if !cookies.iter().any(|(known, _)| known == &name) {
                cookies.push((name, value));
            }
        }
        let mut html = String::new();
        response
            .into_body()
            .into_reader()
            .take(MAX_BOOTSTRAP_BYTES)
            .read_to_string(&mut html)
            .map_err(|e| Error::Transient(e.to_string()))?;
        let visitor_data = extract_visitor_data(&html)
            .ok_or_else(|| Error::Server("YouTube bootstrap missing visitor data".into()))?;
        Ok(VisitorSession {
            visitor_data,
            cookies,
            fetched_at: Instant::now(),
        })
    }

    fn resolve(&self, video_id: &str, jar: &Jar) -> Result<Stream, Error> {
        match self.resolve_direct(video_id, jar) {
            DirectOutcome::Ready(stream) => return Ok(stream),
            DirectOutcome::Unavailable(reason) => return Err(Error::NotFound(reason)),
            DirectOutcome::Fallback(reason) => {
                log::debug!("ytmusic: direct resolve of {video_id} fell back ({reason})");
            }
        }
        if jar.signed_in() {
            let anon = Jar::default();
            match self.resolve_direct(video_id, &anon) {
                DirectOutcome::Ready(stream) => return Ok(stream),
                DirectOutcome::Unavailable(reason) => return Err(Error::NotFound(reason)),
                DirectOutcome::Fallback(reason) => {
                    log::debug!(
                        "ytmusic: anonymous direct resolve of {video_id} fell back ({reason})"
                    );
                }
            }
        }
        self.resolve_ytdlp(video_id, jar)
    }

    fn resolve_direct(&self, video_id: &str, jar: &Jar) -> DirectOutcome {
        let session = match self.session(jar) {
            Ok(session) => session,
            Err(error) => return DirectOutcome::Fallback(error.to_string()),
        };
        let payload = json!({
            "context": {
                "client": {
                    "clientName": "VISIONOS",
                    "clientVersion": VISIONOS_CLIENT_VERSION,
                    "deviceMake": "Apple",
                    "deviceModel": "RealityDevice17,1",
                    "userAgent": VISIONOS_UA,
                    "osName": "visionOS",
                    "osVersion": "26.5.23O471",
                    "hl": "en",
                    "timeZone": "UTC",
                    "utcOffsetMinutes": 0
                }
            },
            "videoId": video_id,
            "playbackContext": {
                "contentPlaybackContext": {
                    "html5Preference": "HTML5_PREF_WANTS"
                }
            },
            "contentCheckOk": true,
            "racyCheckOk": true
        })
        .to_string();
        let cookie = jar.merged_header(&session.cookies);
        let authorization = jar.authorization(YT_ORIGIN, now_secs());
        let response = match self.transport.call(|agent| {
            let mut request = agent
                .post(YT_PLAYER_URL)
                .header("Content-Type", "application/json")
                .header("User-Agent", VISIONOS_UA)
                .header("Origin", YT_ORIGIN)
                .header("X-Youtube-Client-Name", VISIONOS_CLIENT_ID)
                .header("X-Youtube-Client-Version", VISIONOS_CLIENT_VERSION)
                .header("X-Goog-Visitor-Id", &session.visitor_data);
            if !cookie.is_empty() {
                request = request.header("Cookie", &cookie);
            }
            if let Some(auth) = &authorization {
                request = request
                    .header("Authorization", auth)
                    .header("X-Origin", YT_ORIGIN)
                    .header("X-Goog-AuthUser", "0");
            }
            request.send(payload.as_bytes())
        }) {
            Ok(response) => response,
            Err(error) => {
                return DirectOutcome::Fallback(server_http::redact(&error.to_string()));
            }
        };
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            return DirectOutcome::Fallback(format!("player HTTP {status}"));
        }
        let mut text = String::new();
        if let Err(error) = response
            .into_body()
            .into_reader()
            .take(MAX_PLAYER_BYTES)
            .read_to_string(&mut text)
        {
            return DirectOutcome::Fallback(error.to_string());
        }
        let value: Value = match serde_json::from_str(&text) {
            Ok(value) => value,
            Err(error) => return DirectOutcome::Fallback(format!("bad player json: {error}")),
        };
        direct_stream_from(&value)
    }

    fn resolve_ytdlp(&self, video_id: &str, jar: &Jar) -> Result<Stream, Error> {
        if jar.signed_in() {
            match self.run_resolve(video_id, Some(jar)) {
                Ok(stream) => return Ok(stream),
                Err(Error::NotFound(message)) => return Err(Error::NotFound(message)),
                Err(error) => {
                    log::info!(
                        "yt-dlp: signed-in resolve of {video_id} failed ({error}); retrying signed out"
                    );
                }
            }
        }
        let resolved = self.run_resolve(video_id, None);
        if let Err(Error::Server(_)) = &resolved {
            self.tool.update_in_background();
        }
        resolved
    }

    fn run_resolve(&self, video_id: &str, jar: Option<&Jar>) -> Result<Stream, Error> {
        let cookie_file = match jar {
            Some(jar) => Some(
                self.tool
                    .scratch("session", jar.netscape().as_bytes())
                    .map_err(|e| {
                        Error::Server(format!("cannot pass the YouTube sign-in to yt-dlp: {e}"))
                    })?,
            ),
            None => None,
        };
        let mut args: Vec<OsString> = vec![
            "--no-playlist".into(),
            "--no-warnings".into(),
            "--extractor-args".into(),
            "youtube:skip=hls".into(),
            "-f".into(),
            FORMATS.into(),
            "-J".into(),
        ];
        if let Some(file) = &cookie_file {
            args.push("--cookies".into());
            args.push(file.path().into());
        }
        args.push(format!("https://music.youtube.com/watch?v={video_id}").into());
        let output = self.tool.run(&args, RESOLVE_TIMEOUT);
        drop(cookie_file);
        let output = output?;
        if !output.status_ok {
            return Err(classify_failure(&output.stderr));
        }
        let value: Value = serde_json::from_slice(&output.stdout)
            .map_err(|e| Error::Server(format!("yt-dlp printed something unexpected: {e}")))?;
        stream_from(&value).ok_or_else(|| Error::Server("yt-dlp found no audio stream".into()))
    }

    fn get_range(&self, stream: &Stream, start: u64, end: Option<u64>) -> Result<RangeBody, Error> {
        let range = server_http::range_header(start, end);
        let response = self
            .transport
            .call(|agent| {
                let mut request = agent.get(&stream.url);
                for (name, value) in &stream.headers {
                    request = request.header(name, value);
                }
                server_http::with_range(request, &range).call()
            })
            .map_err(|e| Error::Transient(server_http::redact(&e.to_string())))?;
        let status = response.status().as_u16();
        match status {
            200..=299 => server_http::range_body(response).map_err(Error::Transient),
            403 => Err(Error::Auth),
            408 | 429 => Err(Error::Transient(format!("stream HTTP {status}"))),
            404 | 410 => Err(Error::NotFound(format!("stream HTTP {status}"))),
            416 => Err(Error::Server("requested range is past the end".into())),
            500.. => Err(Error::Transient(format!("stream HTTP {status}"))),
            _ => Err(Error::Server(format!("stream HTTP {status}"))),
        }
    }
}

fn refused_stream(error: Error) -> Error {
    match error {
        Error::Auth => Error::Server("YouTube refused the audio stream".into()),
        other => other,
    }
}

pub(crate) fn extract_visitor_data(html: &str) -> Option<String> {
    for needle in ["\"VISITOR_DATA\":\"", "\"visitorData\":\""] {
        if let Some(start) = html.find(needle) {
            let rest = &html[start + needle.len()..];
            if let Some(end) = rest.find('"') {
                let value = &rest[..end];
                if !value.is_empty() && value.len() <= 2048 && !value.contains('\\') {
                    return Some(value.to_string());
                }
            }
        }
    }
    None
}

fn extract_set_cookies(headers: &ureq::http::HeaderMap) -> Vec<(String, String)> {
    let mut cookies: Vec<(String, String)> = Vec::new();
    for value in headers.get_all("set-cookie") {
        let Ok(raw) = value.to_str() else {
            continue;
        };
        let pair = raw.split(';').next().unwrap_or_default();
        let Some((name, val)) = pair.split_once('=') else {
            continue;
        };
        let (name, val) = (name.trim(), val.trim());
        if name.is_empty() || val.is_empty() {
            continue;
        }
        match cookies.iter_mut().find(|(known, _)| known == name) {
            Some(existing) => existing.1 = val.to_string(),
            None => cookies.push((name.to_string(), val.to_string())),
        }
    }
    cookies
}

pub(crate) fn direct_stream_from(value: &Value) -> DirectOutcome {
    let status = value
        .get("playabilityStatus")
        .and_then(|s| s.get("status"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let reason = value
        .get("playabilityStatus")
        .and_then(|s| s.get("reason"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    if status == "ERROR" && UNAVAILABLE.iter().any(|needle| reason.contains(needle)) {
        return DirectOutcome::Unavailable(reason.to_string());
    }
    if status != "OK" {
        return DirectOutcome::Fallback(if reason.is_empty() {
            format!("playability {status}")
        } else {
            format!("playability {status}: {reason}")
        });
    }
    let Some(formats) = value
        .get("streamingData")
        .and_then(|data| data.get("adaptiveFormats"))
        .and_then(Value::as_array)
    else {
        return DirectOutcome::Fallback("no adaptiveFormats".into());
    };
    let best = formats
        .iter()
        .filter_map(|format| {
            if format.get("drmFamilies").is_some()
                || format.get("isDrm").and_then(Value::as_bool) == Some(true)
            {
                return None;
            }
            let mime = format.get("mimeType").and_then(Value::as_str)?;
            if !mime.starts_with("audio/mp4") {
                return None;
            }
            let url = format.get("url").and_then(Value::as_str)?;
            if !url.starts_with("https://") {
                return None;
            }
            let itag = format.get("itag").and_then(Value::as_u64).unwrap_or(0);
            let bitrate = format
                .get("averageBitrate")
                .or_else(|| format.get("bitrate"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let size = format
                .get("contentLength")
                .and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok()));
            let priority = (itag == 141, itag == 140, bitrate);
            Some((priority, url, size, bitrate))
        })
        .max_by_key(|(priority, _, _, _)| *priority);
    let Some((_, url, size, bitrate)) = best else {
        return DirectOutcome::Fallback("no direct audio/mp4 format".into());
    };
    let expires_at = query_param(url, "expire")
        .and_then(|value| value.parse().ok())
        .unwrap_or_else(|| now_secs() + DEFAULT_LIFETIME_SECS);
    let bitrate_kbps = (bitrate > 0).then(|| ((bitrate + 500) / 1000) as u32);
    DirectOutcome::Ready(Stream {
        url: url.to_string(),
        extension: EXTENSION.to_string(),
        size,
        bitrate_kbps,
        headers: vec![("User-Agent".into(), VISIONOS_UA.into())],
        expires_at,
        available_at: None,
        direct: true,
    })
}

pub fn stream_from(value: &Value) -> Option<Stream> {
    let url = value.get("url")?.as_str()?;
    if !url.starts_with("https://") {
        return None;
    }
    let extension = value
        .get("ext")
        .and_then(Value::as_str)
        .unwrap_or(EXTENSION);
    if extension != EXTENSION {
        return None;
    }
    let extension = extension.to_string();
    let size = value
        .get("filesize")
        .and_then(Value::as_u64)
        .or_else(|| value.get("filesize_approx").and_then(Value::as_u64));
    let bitrate_kbps = value
        .get("abr")
        .and_then(Value::as_f64)
        .filter(|abr| *abr > 0.0)
        .map(|abr| abr.round() as u32);
    let headers = value
        .get("http_headers")
        .and_then(Value::as_object)
        .map(|headers| {
            headers
                .iter()
                .filter(|(name, _)| !name.eq_ignore_ascii_case("cookie"))
                .filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default();
    let expires_at = query_param(url, "expire")
        .and_then(|value| value.parse().ok())
        .unwrap_or_else(|| now_secs() + DEFAULT_LIFETIME_SECS);
    let available_at = value.get("available_at").and_then(Value::as_u64);
    Some(Stream {
        available_at,
        url: url.to_string(),
        extension,
        size,
        bitrate_kbps,
        headers,
        expires_at,
        direct: false,
    })
}

fn query_param<'a>(url: &'a str, name: &str) -> Option<&'a str> {
    let (_, query) = url.split_once('?')?;
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == name).then_some(value)
    })
}

pub fn classify_failure(stderr: &str) -> Error {
    let message = last_error(stderr).unwrap_or_else(|| "yt-dlp failed".to_string());
    if UNAVAILABLE.iter().any(|needle| message.contains(needle)) {
        Error::NotFound(message)
    } else if NETWORK.iter().any(|needle| message.contains(needle)) {
        Error::Transient(message)
    } else {
        Error::Server(message)
    }
}
