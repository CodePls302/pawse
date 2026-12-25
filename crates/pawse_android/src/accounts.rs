//! Servers, services and what is sent to them: everything that comes with a secret.
//!
//! Kept apart from the settings, in a folder Android leaves out of backups. The secrets in
//! it are sealed with a key that only the phone's keystore can open, see `Keys.java`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use online::accounts::*;
use online::servers::{RemoteConfig, RemoteServer, ServerKind};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// With the desktop's names.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Accounts {
    pub subsonic_servers: Vec<SubsonicServer>,
    pub jellyfin_servers: Vec<JellyfinServer>,
    pub dlna_servers: Vec<DlnaServer>,
    pub torrent_sources: Vec<TorrentSource>,
    pub spotify_accounts: Vec<SpotifyAccount>,
    pub youtube_music_accounts: Vec<YouTubeMusicAccount>,
    pub scrobble: ScrobbleSettings,
    /// When each server was last read, in Unix seconds, by its key.
    pub synced: BTreeMap<String, u64>,
    #[serde(flatten)]
    other: Map<String, Value>,
}

impl Accounts {
    pub fn configured(&self) -> Configured<'_> {
        Configured {
            subsonic: &self.subsonic_servers,
            jellyfin: &self.jellyfin_servers,
            dlna: &self.dlna_servers,
            torrents: &self.torrent_sources,
            spotify: &self.spotify_accounts,
            youtube_music: &self.youtube_music_accounts,
        }
    }

    pub fn remove(&mut self, server: &RemoteServer) {
        let uri = &server.uri;
        match server.kind() {
            ServerKind::Subsonic => self.subsonic_servers.retain(|s| s.source_uri() != *uri),
            ServerKind::Jellyfin => self.jellyfin_servers.retain(|s| s.source_uri() != *uri),
            ServerKind::Dlna => self.dlna_servers.retain(|s| s.source_uri() != *uri),
            ServerKind::Torrent => self.torrent_sources.retain(|s| s.source_uri() != *uri),
            ServerKind::Spotify => self.spotify_accounts.retain(|s| s.source_uri() != *uri),
            ServerKind::YouTubeMusic => {
                self.youtube_music_accounts
                    .retain(|s| s.source_uri() != *uri);
            }
        }
        self.synced.remove(&server.key());
        self.scrobble.servers.remove(&server.key());
    }

    /// A media server on the network that changed its address. `true` if one did.
    pub fn moved(&mut self, config: &RemoteConfig) -> bool {
        let RemoteConfig::Dlna(config) = config else {
            return false;
        };
        let server = self
            .dlna_servers
            .iter_mut()
            .find(|server| server.udn.eq_ignore_ascii_case(&config.udn));
        match server {
            Some(server) if server.location != config.location => {
                server.location.clone_from(&config.location);
                true
            }
            _ => false,
        }
    }
}

pub struct Vault {
    file: PathBuf,
    accounts: Mutex<Accounts>,
    /// Whether there is a key to seal with.
    open: AtomicBool,
}

impl Vault {
    pub fn new(directory: &Path) -> Self {
        Self {
            file: directory.join("accounts.json"),
            accounts: Mutex::default(),
            open: AtomicBool::new(false),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Accounts> {
        self.accounts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Read the accounts, once the key to them is set.
    pub fn unlock(&self) {
        let stored = std::fs::read(&self.file).ok();
        let stored = stored.and_then(|bytes| serde_json::from_slice(&bytes).ok());
        *self.lock() = read(stored.unwrap_or_default());
        self.open.store(true, Ordering::Release);
    }

    pub fn is_open(&self) -> bool {
        self.open.load(Ordering::Acquire)
    }

    pub fn get(&self) -> Accounts {
        self.lock().clone()
    }

    pub fn with<T>(&self, look: impl FnOnce(&Accounts) -> T) -> T {
        look(&self.lock())
    }

    /// Change the accounts and store them. Refuses without a key, so that no secret is ever
    /// written with a protection that is none.
    pub fn change(&self, change: impl FnOnce(&mut Accounts)) -> Result<(), String> {
        if !self.is_open() {
            return Err("the phone's keystore is not available".into());
        }
        let mut accounts = self.lock();
        let mut next = accounts.clone();
        change(&mut next);
        let bytes = serde_json::to_vec_pretty(&next).map_err(|e| e.to_string())?;
        let fresh = self.file.with_extension("new");
        std::fs::write(&fresh, bytes)
            .and_then(|()| std::fs::rename(&fresh, &self.file))
            .map_err(|error| i18n::strings().failed_save_settings(&error.to_string()))?;
        *accounts = next;
        Ok(())
    }
}

/// One unreadable entry costs that entry, not all the accounts.
fn read(stored: Map<String, Value>) -> Accounts {
    if let Ok(all) = serde_json::from_value(Value::Object(stored.clone())) {
        return all;
    }
    let mut kept = Map::new();
    for (key, value) in stored {
        let value = match value {
            Value::Array(items) => {
                let fits = |item: &Value| {
                    let one = Map::from_iter([(key.clone(), Value::Array(vec![item.clone()]))]);
                    serde_json::from_value::<Accounts>(Value::Object(one)).is_ok()
                };
                Value::Array(items.into_iter().filter(fits).collect())
            }
            value => value,
        };
        let one = Map::from_iter([(key.clone(), value.clone())]);
        if serde_json::from_value::<Accounts>(Value::Object(one)).is_ok() {
            kept.insert(key, value);
        } else {
            log::warn!("accounts: {key} is unreadable");
        }
    }
    serde_json::from_value(Value::Object(kept)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream::tests::scratch_dir;

    fn a_server(name: &str) -> SubsonicServer {
        SubsonicServer {
            url: "http://nas:4533/".into(),
            username: name.into(),
            password: "correct horse".into(),
        }
    }

    #[test]
    fn a_password_is_stored_sealed_and_only_with_a_key() {
        let dir = scratch_dir("vault");
        let _ = std::fs::remove_file(dir.join("accounts.json"));
        let vault = Vault::new(&dir);
        let add = |vault: &Vault| vault.change(|a| a.subsonic_servers.push(a_server("me")));
        assert!(add(&vault).is_err());
        assert!(!dir.join("accounts.json").exists());

        vault.unlock();
        add(&vault).unwrap();
        let text = std::fs::read_to_string(dir.join("accounts.json")).unwrap();
        assert!(text.contains("nas:4533") && !text.contains("correct horse"));

        let again = Vault::new(&dir);
        again.unlock();
        assert_eq!(again.get().subsonic_servers, [a_server("me")]);
    }

    #[test]
    fn a_broken_account_does_not_take_the_others_with_it() {
        let stored = serde_json::json!({
            "subsonic_servers": [{ "url": 1 }, a_server("me")],
            "scrobble": 3,
            "later": { "kept": true },
        });
        let Value::Object(stored) = stored else {
            unreachable!()
        };
        let accounts = read(stored);
        assert_eq!(accounts.subsonic_servers, [a_server("me")]);
        assert_eq!(accounts.scrobble, ScrobbleSettings::default());
        assert!(accounts.other.contains_key("later"));
    }
}
