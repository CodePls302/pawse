use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use server_http::Transport;

use crate::Error;
use crate::http::{self, Grant, RateGate};

const REFRESH_MARGIN: u64 = 60;
const DEFAULT_LIFETIME: u64 = 3600;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Tokens {
    pub client_id: String,
    pub user_id: String,
    pub refresh_token: String,
    pub access_token: String,
    pub expires_at: u64,
}

impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tokens")
            .field("user_id", &self.user_id)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

impl Tokens {
    pub fn from_grant(client_id: &str, grant: Grant) -> Result<Self, Error> {
        let (Some(access_token), Some(refresh_token)) = (grant.access_token, grant.refresh_token)
        else {
            return Err(Error::Server("token: reply without tokens".into()));
        };
        Ok(Self {
            client_id: client_id.to_string(),
            user_id: String::new(),
            refresh_token,
            access_token,
            expires_at: now() + grant.expires_in.unwrap_or(DEFAULT_LIFETIME),
        })
    }

    fn fresh(&self) -> bool {
        !self.access_token.is_empty() && self.expires_at > now() + REFRESH_MARGIN
    }
}

#[derive(Serialize, Deserialize)]
struct TokenFile {
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    user_id: String,
    #[serde(with = "secret_store::serde_string")]
    refresh_token: String,
    #[serde(default, with = "secret_store::serde_string")]
    access_token: String,
    #[serde(default)]
    expires_at: u64,
}

pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(crate) fn read_tokens(path: &Path) -> Result<Tokens, Error> {
    let text = std::fs::read_to_string(path).map_err(|e| {
        if e.kind() != std::io::ErrorKind::NotFound {
            log::warn!("spotify: cannot read the token file: {e}");
        }
        Error::Auth
    })?;
    let file: TokenFile = serde_json::from_str(&text).map_err(|e| {
        log::warn!("spotify: the token file is unreadable: {e}");
        Error::Auth
    })?;
    if file.refresh_token.is_empty() || secret_store::is_sealed(&file.refresh_token) {
        log::warn!("spotify: the token file holds no usable refresh token");
        return Err(Error::Auth);
    }
    let access_token = if secret_store::is_sealed(&file.access_token) {
        String::new()
    } else {
        file.access_token
    };
    Ok(Tokens {
        client_id: file.client_id,
        user_id: file.user_id,
        refresh_token: file.refresh_token,
        access_token,
        expires_at: file.expires_at,
    })
}

pub(crate) fn write_tokens(path: &Path, tokens: &Tokens) -> Result<(), Error> {
    let file = TokenFile {
        client_id: tokens.client_id.clone(),
        user_id: tokens.user_id.clone(),
        refresh_token: tokens.refresh_token.clone(),
        access_token: tokens.access_token.clone(),
        expires_at: tokens.expires_at,
    };
    let json = serde_json::to_vec_pretty(&file)
        .map_err(|e| Error::Server(format!("cannot seal the Spotify sign-in: {e}")))?;
    write_atomic(path, &json)
        .map_err(|e| Error::Server(format!("cannot save the Spotify sign-in: {e}")))
}

fn temp_path(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_else(|| "spotify".into());
    name.push(".tmp");
    path.with_file_name(name)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = temp_path(path);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options.open(&tmp).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()
    });
    if let Err(error) = written.and_then(|()| std::fs::rename(&tmp, path)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }
    Ok(())
}

#[derive(Default)]
struct State {
    tokens: Option<Tokens>,
    forgotten: bool,
}

pub(crate) struct Session {
    path: PathBuf,
    pub transport: Transport,
    pub rate_gate: RateGate,
    state: Mutex<State>,
}

static SESSIONS: OnceLock<Mutex<HashMap<PathBuf, Arc<Session>>>> = OnceLock::new();

fn sessions() -> MutexGuard<'static, HashMap<PathBuf, Arc<Session>>> {
    lock(SESSIONS.get_or_init(Default::default))
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(crate) fn session(path: &Path) -> Arc<Session> {
    let mut sessions = sessions();
    Arc::clone(sessions.entry(path.to_path_buf()).or_insert_with(|| {
        Arc::new(Session {
            path: path.to_path_buf(),
            transport: Transport::new(),
            rate_gate: RateGate::default(),
            state: Mutex::new(State::default()),
        })
    }))
}

pub(crate) fn install(path: &Path, tokens: &Tokens) -> Result<(), Error> {
    let session = session(path);
    let mut state = lock(&session.state);
    write_tokens(path, tokens)?;
    state.tokens = Some(tokens.clone());
    state.forgotten = false;
    Ok(())
}

pub(crate) fn forget(path: &Path) {
    let session = sessions().remove(path);
    let state = session.as_ref().map(|session| lock(&session.state));
    if let Some(mut state) = state {
        state.forgotten = true;
        state.tokens = None;
    }
    for file in [path.to_path_buf(), temp_path(path)] {
        if let Err(e) = std::fs::remove_file(&file)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("spotify: cannot delete the token file: {e}");
        }
    }
}

impl Session {
    pub fn access_token(
        &self,
        client_id: &str,
        user_id: &str,
        rejected: Option<&str>,
    ) -> Result<String, Error> {
        let mut state = lock(&self.state);
        if state.forgotten {
            return Err(Error::Auth);
        }
        if state.tokens.is_none() {
            state.tokens = Some(read_tokens(&self.path)?);
        }
        let Some(tokens) = state.tokens.as_mut() else {
            return Err(Error::Auth);
        };
        if !user_id.is_empty() && !tokens.user_id.is_empty() && tokens.user_id != user_id {
            log::warn!("spotify: the token file belongs to another account");
            return Err(Error::Auth);
        }
        let rejected = rejected.is_some_and(|token| token == tokens.access_token);
        if rejected || !tokens.fresh() {
            self.refresh(tokens, client_id)?;
        }
        Ok(tokens.access_token.clone())
    }

    fn refresh(&self, tokens: &mut Tokens, client_id: &str) -> Result<(), Error> {
        if tokens.client_id.is_empty() {
            tokens.client_id = client_id.to_string();
        }
        let grant = http::token_request(
            &self.transport,
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", &tokens.refresh_token),
                ("client_id", &tokens.client_id),
            ],
        )?;
        let Some(access_token) = grant.access_token else {
            return Err(Error::Server("token: reply without an access token".into()));
        };
        tokens.access_token = access_token;
        tokens.expires_at = now() + grant.expires_in.unwrap_or(DEFAULT_LIFETIME);
        let rotated = grant.refresh_token.is_some();
        if let Some(refresh_token) = grant.refresh_token {
            tokens.refresh_token = refresh_token;
        }
        if let Err(error) = write_tokens(&self.path, tokens) {
            if rotated {
                log::error!("spotify: a rotated refresh token could not be saved: {error}");
            } else {
                log::warn!("spotify: {error}");
            }
        }
        Ok(())
    }
}
