use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Deserialize;
use server_http::{Transport, lenient};
use ureq::Body;
use ureq::http::Response;

use crate::Error;

pub(crate) const API_BASE: &str = "https://api.spotify.com/v1";
pub(crate) const NEXT_PREFIX: &str = "https://api.spotify.com/";
pub(crate) const AUTHORIZE_URL: &str = "https://accounts.spotify.com/authorize";
pub(crate) const TOKEN_URL: &str = "https://accounts.spotify.com/api/token";

const MAX_ATTEMPTS: u32 = 4;
const DEFAULT_RETRY_AFTER: u64 = 5;
const MAX_RETRY_AFTER: u64 = 30;
const MAX_ERROR_BODY: u64 = 64 * 1024;
const MAX_MESSAGE: usize = 200;

pub(crate) type Reply = Response<Body>;

#[derive(Default)]
pub(crate) struct RateGate {
    until: Mutex<Option<Instant>>,
}

impl RateGate {
    pub fn wait(&self) {
        let sleep = {
            let until = self.until.lock().unwrap_or_else(|e| e.into_inner());
            until.and_then(|at| at.checked_duration_since(Instant::now()))
        };
        if let Some(delay) = sleep {
            std::thread::sleep(delay);
        }
    }

    pub fn backoff(&self, delay: Duration) {
        let target = Instant::now() + delay;
        let mut until = self.until.lock().unwrap_or_else(|e| e.into_inner());
        if until.is_none_or(|current| target > current) {
            *until = Some(target);
        }
    }
}

pub(crate) fn send(
    transport: &Transport,
    request: impl Fn(&ureq::Agent) -> Result<Reply, ureq::Error>,
) -> Result<Reply, Error> {
    send_gated(transport, None, request)
}

pub(crate) fn send_gated(
    transport: &Transport,
    gate: Option<&RateGate>,
    request: impl Fn(&ureq::Agent) -> Result<Reply, ureq::Error>,
) -> Result<Reply, Error> {
    let mut attempt = 1;
    loop {
        if let Some(gate) = gate {
            gate.wait();
        }
        let response = transport.call(&request).map_err(transient)?;
        if response.status().as_u16() == 429 && attempt < MAX_ATTEMPTS {
            let wait = retry_after(&response);
            let delay = Duration::from_secs(wait);
            log::info!("spotify: rate limited, retrying in {wait} s");
            if let Some(gate) = gate {
                gate.backoff(delay);
                gate.wait();
            } else {
                std::thread::sleep(delay);
            }
            attempt += 1;
            continue;
        }
        return Ok(response);
    }
}

pub(crate) fn transient(error: ureq::Error) -> Error {
    Error::Transient(server_http::redact(&error.to_string()))
}

pub(crate) fn retry_after(response: &Reply) -> u64 {
    response
        .headers()
        .get("retry-after")
        .and_then(|value| value.to_str().ok())
        .and_then(parse_retry_after)
        .unwrap_or(DEFAULT_RETRY_AFTER)
}

pub(crate) fn parse_retry_after(value: &str) -> Option<u64> {
    value
        .trim()
        .parse::<u64>()
        .ok()
        .map(|secs| secs.min(MAX_RETRY_AFTER))
}

pub(crate) fn check_status(response: Reply, what: &str) -> Result<Reply, Error> {
    let status = response.status().as_u16();
    if (200..300).contains(&status) {
        return Ok(response);
    }
    let message = error_message(response);
    let detail = |fallback: String| match &message {
        Some(message) => format!("{fallback}: {message}"),
        None => fallback,
    };
    Err(match status {
        401 => Error::Auth,
        403 => Error::Forbidden(detail(what.to_string())),
        404 => Error::NotFound(what.to_string()),
        429 => Error::Transient(format!("{what}: rate limited by Spotify")),
        500.. => Error::Transient(format!("{what}: HTTP {status}")),
        _ => Error::Server(detail(format!("{what}: HTTP {status}"))),
    })
}

#[derive(Deserialize, Default)]
struct ErrorBody {
    #[serde(default, deserialize_with = "lenient::object")]
    error: ErrorDetail,
    #[serde(default, deserialize_with = "lenient::opt_text")]
    error_description: Option<String>,
}

#[derive(Deserialize, Default)]
struct ErrorDetail {
    #[serde(default, deserialize_with = "lenient::opt_text")]
    message: Option<String>,
}

fn error_message(response: Reply) -> Option<String> {
    let bytes = server_http::read_capped(response.into_body(), MAX_ERROR_BODY).ok()?;
    parse_error_message(&bytes)
}

pub(crate) fn parse_error_message(bytes: &[u8]) -> Option<String> {
    let body: ErrorBody = serde_json::from_slice(bytes).ok()?;
    let message = body.error.message.or(body.error_description)?;
    let message = server_http::redact(message.trim());
    let short: String = message
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_MESSAGE)
        .collect();
    Some(short).filter(|m| !m.is_empty())
}

pub(crate) fn read_json<T: for<'de> Deserialize<'de>>(
    response: Reply,
    what: &str,
) -> Result<T, Error> {
    serde_json::from_reader(response.into_body().into_reader()).map_err(|e| {
        if e.is_io() || e.is_eof() {
            Error::Transient(format!("{what}: the reply was cut off"))
        } else {
            Error::Server(format!("{what}: unexpected reply ({e})"))
        }
    })
}

#[derive(Default, Deserialize)]
pub(crate) struct Grant {
    #[serde(default, deserialize_with = "lenient::opt_id")]
    pub access_token: Option<String>,
    #[serde(default, deserialize_with = "lenient::opt_id")]
    pub refresh_token: Option<String>,
    #[serde(default, deserialize_with = "lenient::number")]
    pub expires_in: Option<u64>,
}

impl std::fmt::Debug for Grant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Grant")
            .field("expires_in", &self.expires_in)
            .finish_non_exhaustive()
    }
}

#[derive(Deserialize, Default)]
struct GrantError {
    #[serde(default, deserialize_with = "lenient::opt_text")]
    error: Option<String>,
}

pub(crate) fn token_request(transport: &Transport, form: &[(&str, &str)]) -> Result<Grant, Error> {
    let response = send(transport, |agent| {
        agent.post(TOKEN_URL).send_form(form.iter().copied())
    })?;
    let status = response.status().as_u16();
    match status {
        200..=299 => read_json(response, "token"),
        400 | 401 => {
            let bytes =
                server_http::read_capped(response.into_body(), MAX_ERROR_BODY).unwrap_or_default();
            let code = serde_json::from_slice::<GrantError>(&bytes)
                .ok()
                .and_then(|body| body.error)
                .unwrap_or_else(|| format!("HTTP {status}"));
            log::warn!(
                "spotify: the token endpoint refused the grant: {}",
                short_code(&code)
            );
            Err(Error::Auth)
        }
        _ => Err(check_status(response, "token")
            .err()
            .unwrap_or_else(|| Error::Server(format!("token: HTTP {status}")))),
    }
}

fn short_code(code: &str) -> String {
    code.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == ' ')
        .take(64)
        .collect()
}

pub(crate) fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

pub(crate) fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() && hex_pair(bytes[i + 1], bytes[i + 2]).is_some() => {
                out.extend(hex_pair(bytes[i + 1], bytes[i + 2]));
                i += 2;
            }
            byte => out.push(byte),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_pair(high: u8, low: u8) -> Option<u8> {
    let digit = |b: u8| (b as char).to_digit(16);
    Some((digit(high)? * 16 + digit(low)?) as u8)
}
