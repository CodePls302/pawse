use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use server_http::Transport;
use sha2::{Digest, Sha256};

use crate::http::{self, AUTHORIZE_URL, encode};
use crate::session::Tokens;
use crate::{Account, Error, REDIRECT_PORT, REDIRECT_URI, SCOPES};

const POLL: Duration = Duration::from_millis(100);
const READ_TIMEOUT: Duration = Duration::from_secs(2);
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_REQUEST: usize = 16 * 1024;

pub struct PendingLogin {
    listener: TcpListener,
    url: String,
    client_id: String,
    verifier: String,
    state: String,
}

impl std::fmt::Debug for PendingLogin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingLogin").finish_non_exhaustive()
    }
}

pub fn begin_login(client_id: &str) -> Result<PendingLogin, Error> {
    let client_id = client_id.trim();
    if client_id.is_empty() {
        return Err(Error::Server(
            "enter the Client ID of your Spotify app".into(),
        ));
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, REDIRECT_PORT)).map_err(|e| {
        if e.kind() == ErrorKind::AddrInUse {
            Error::Server(format!(
                "port {REDIRECT_PORT} is in use by another program; close it and try again"
            ))
        } else {
            Error::Server(format!("cannot listen on port {REDIRECT_PORT}: {e}"))
        }
    })?;
    PendingLogin::with_listener(listener, client_id)
}

impl PendingLogin {
    pub(crate) fn with_listener(listener: TcpListener, client_id: &str) -> Result<Self, Error> {
        listener
            .set_nonblocking(true)
            .map_err(|e| Error::Server(format!("cannot listen for the sign-in: {e}")))?;
        let verifier = URL_SAFE_NO_PAD.encode(random::<64>()?);
        let state = URL_SAFE_NO_PAD.encode(random::<16>()?);
        let url = authorize_url(client_id, &challenge(&verifier), &state);
        Ok(Self {
            listener,
            url,
            client_id: client_id.to_string(),
            verifier,
            state,
        })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn finish(self, timeout: Duration, cancelled: &dyn Fn() -> bool) -> Result<Account, Error> {
        let deadline = Instant::now() + timeout;
        loop {
            if cancelled() {
                return Err(Error::Server("Spotify sign-in was cancelled".into()));
            }
            if Instant::now() >= deadline {
                return Err(Error::Transient(
                    "no answer from the browser; try signing in again".into(),
                ));
            }
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if let Some(result) = self.answer(stream, deadline, cancelled) {
                        return result;
                    }
                }
                Err(e)
                    if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::Interrupted =>
                {
                    std::thread::sleep(POLL);
                }
                Err(e) => return Err(Error::Server(format!("sign-in listener failed: {e}"))),
            }
        }
    }

    fn answer(
        &self,
        mut stream: TcpStream,
        deadline: Instant,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<Result<Account, Error>> {
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
        let line = read_request_line(&mut stream, deadline.min(Instant::now() + READ_TIMEOUT))?;
        let Some(callback) = parse_callback(&line) else {
            respond(&mut stream, 404, "Not found", "Not found.");
            return None;
        };
        let result = if cancelled() {
            Err(Error::Server("Spotify sign-in was cancelled".into()))
        } else {
            self.complete(callback)
        };
        match &result {
            Ok(_) => respond(
                &mut stream,
                200,
                "Pawse is connected",
                "Pawse is connected to Spotify. You can close this tab.",
            ),
            Err(error) => respond(
                &mut stream,
                400,
                "Spotify sign-in failed",
                &format!("Pawse could not connect to Spotify: {error}"),
            ),
        }
        Some(result)
    }

    fn complete(&self, callback: Callback) -> Result<Account, Error> {
        if callback.state.as_deref() != Some(self.state.as_str()) {
            return Err(Error::Server(
                "the browser answered for a different sign-in; try again".into(),
            ));
        }
        if let Some(error) = callback.error {
            return Err(match error.as_str() {
                "access_denied" => Error::Auth,
                other => Error::Server(format!(
                    "Spotify refused the sign-in ({})",
                    other
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .take(64)
                        .collect::<String>()
                )),
            });
        }
        let Some(code) = callback.code.filter(|code| !code.is_empty()) else {
            return Err(Error::Server("Spotify sent no authorization code".into()));
        };
        let transport = Transport::new();
        let grant = http::token_request(
            &transport,
            &[
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("redirect_uri", REDIRECT_URI),
                ("client_id", &self.client_id),
                ("code_verifier", &self.verifier),
            ],
        )?;
        let mut tokens = Tokens::from_grant(&self.client_id, grant)?;
        let me = crate::me(&transport, &tokens.access_token)?;
        tokens.user_id = me.0.clone();
        Ok(Account {
            user_id: me.0,
            display_name: me.1,
            tokens,
        })
    }
}

fn random<const N: usize>() -> Result<[u8; N], Error> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes)
        .map_err(|e| Error::Server(format!("no secure random numbers: {e}")))?;
    Ok(bytes)
}

pub(crate) fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

pub(crate) fn authorize_url(client_id: &str, challenge: &str, state: &str) -> String {
    let params = [
        ("response_type", "code"),
        ("client_id", client_id),
        ("redirect_uri", REDIRECT_URI),
        ("code_challenge_method", "S256"),
        ("code_challenge", challenge),
        ("state", state),
        ("scope", SCOPES),
    ];
    let query: Vec<String> = params
        .iter()
        .map(|(key, value)| format!("{key}={}", encode(value)))
        .collect();
    format!("{AUTHORIZE_URL}?{}", query.join("&"))
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Callback {
    pub code: Option<String>,
    pub state: Option<String>,
    pub error: Option<String>,
}

pub(crate) fn parse_callback(request_line: &str) -> Option<Callback> {
    let mut parts = request_line.split_whitespace();
    if parts.next()? != "GET" {
        return None;
    }
    let target = parts.next()?;
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if path != "/callback" {
        return None;
    }
    let mut callback = Callback::default();
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let value = Some(http::decode(value));
        match http::decode(key).as_str() {
            "code" => callback.code = value,
            "state" => callback.state = value,
            "error" => callback.error = value,
            _ => {}
        }
    }
    Some(callback)
}

fn read_request_line(stream: &mut TcpStream, deadline: Instant) -> Option<String> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 1024];
    while buffer.len() < MAX_REQUEST {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())?;
        stream.set_read_timeout(Some(remaining)).ok()?;
        let read = stream.read(&mut chunk).ok()?;
        if read == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..read]);
        if buffer.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    let text = String::from_utf8_lossy(&buffer);
    let line = text.lines().next()?.trim();
    Some(line.to_string()).filter(|line| !line.is_empty())
}

fn respond(stream: &mut TcpStream, status: u16, title: &str, message: &str) {
    let reason = match status {
        200 => "OK",
        404 => "Not Found",
        _ => "Bad Request",
    };
    let body = format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>{}</title>\
         <style>body{{font:16px system-ui,sans-serif;background:#121212;color:#eee;\
         display:flex;align-items:center;justify-content:center;height:100vh;margin:0}}\
         p{{max-width:32em;text-align:center}}</style></head><body><p>{}</p></body></html>",
        escape(title),
        escape(message)
    );
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream
        .write_all(head.as_bytes())
        .and_then(|()| stream.write_all(body.as_bytes()))
        .and_then(|()| stream.flush());
}

fn escape(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".to_string(),
            '>' => "&gt;".to_string(),
            '"' => "&quot;".to_string(),
            '\'' => "&#39;".to_string(),
            c => c.to_string(),
        })
        .collect()
}
