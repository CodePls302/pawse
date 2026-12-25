use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::servers::torrent::TorrentHost;
use crate::servers::{RemoteConfig, RemoteServer};

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubsonicServer {
    pub url: String,
    pub username: String,
    #[serde(with = "secret_store::serde_string")]
    pub password: String,
}

impl SubsonicServer {
    pub fn normalized_url(&self) -> String {
        self.url.trim().trim_end_matches('/').to_string()
    }

    pub fn source_uri(&self) -> String {
        format!("{}@{}", self.username.trim(), self.normalized_url())
    }

    pub fn config(&self) -> subsonic::Config {
        subsonic::Config {
            url: self.normalized_url(),
            username: self.username.trim().to_string(),
            password: self.password.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JellyfinServer {
    pub url: String,
    pub username: String,
    pub user_id: String,
    #[serde(with = "secret_store::serde_string")]
    pub token: String,
    pub device_id: String,
}

impl JellyfinServer {
    pub fn normalized_url(&self) -> String {
        self.url.trim().trim_end_matches('/').to_string()
    }

    pub fn source_uri(&self) -> String {
        format!("{}@{}", self.username.trim(), self.normalized_url())
    }

    pub fn config(&self) -> jellyfin::Config {
        jellyfin::Config {
            url: self.normalized_url(),
            user_id: self.user_id.clone(),
            token: self.token.clone(),
            device_id: self.device_id.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpotifyAccount {
    pub client_id: String,
    pub user_id: String,
    pub display_name: String,
}

impl SpotifyAccount {
    pub fn source_uri(&self) -> String {
        self.user_id.clone()
    }

    pub fn title(&self) -> String {
        if self.display_name.trim().is_empty() || self.display_name == self.user_id {
            self.user_id.clone()
        } else {
            format!("{} ({})", self.display_name, self.user_id)
        }
    }

    pub fn config(&self, youtube: youtube_music::Config) -> crate::servers::SpotifyConfig {
        crate::servers::SpotifyConfig {
            api: spotify::Config {
                client_id: self.client_id.clone(),
                user_id: self.user_id.clone(),
                token_file: crate::servers::spotify::token_file(&self.user_id),
            },
            youtube,
            matches: crate::servers::spotify::matches_file(&self.user_id),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct YouTubeMusicAccount {
    pub name: String,
    #[serde(default)]
    pub handle: Option<String>,
    #[serde(with = "secret_store::serde_string")]
    pub cookie: String,
    #[serde(default)]
    pub browser: Option<String>,
    #[serde(default)]
    pub auth_user: u32,
    #[serde(default)]
    pub page_id: Option<String>,
}

impl std::fmt::Debug for YouTubeMusicAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("YouTubeMusicAccount")
            .field("name", &self.name)
            .field("handle", &self.handle)
            .field("browser", &self.browser)
            .field("auth_user", &self.auth_user)
            .field("has_page_id", &self.page_id.is_some())
            .finish_non_exhaustive()
    }
}

pub fn replace_or_push<T>(list: &mut Vec<T>, item: T, key: impl Fn(&T) -> String) {
    let wanted = key(&item);
    match list.iter().position(|existing| key(existing) == wanted) {
        Some(at) => list[at] = item,
        None => list.push(item),
    }
}

impl YouTubeMusicAccount {
    pub fn source_uri(&self) -> String {
        if let Some(handle) = self.handle.as_deref().filter(|h| !h.trim().is_empty()) {
            return handle.to_string();
        }
        if let Some(page_id) = self.page_id.as_deref().filter(|p| !p.trim().is_empty()) {
            return format!("{}#{page_id}", self.name);
        }
        if self.auth_user > 0 {
            return format!("{}#{}", self.name, self.auth_user);
        }
        self.name.clone()
    }

    pub fn title(&self) -> String {
        match &self.handle {
            Some(handle) if !handle.trim().is_empty() && *handle != self.name => {
                format!("{} ({handle})", self.name)
            }
            _ => self.name.clone(),
        }
    }

    pub fn config(&self) -> youtube_music::Config {
        youtube_music::Config {
            cookie: self.cookie.clone(),
            auth_user: self.auth_user,
            page_id: self.page_id.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DlnaServer {
    pub udn: String,
    pub location: String,
    pub name: String,
}

impl DlnaServer {
    pub fn source_uri(&self) -> String {
        self.udn.trim().to_ascii_lowercase()
    }

    pub fn config(&self) -> dlna::Config {
        dlna::Config {
            udn: self.udn.clone(),
            location: self.location.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TorrentSource {
    pub info_hash: String,
    pub name: String,
}

impl TorrentSource {
    pub fn source_uri(&self) -> String {
        format!("btih:{}", self.info_hash)
    }

    pub fn config(
        &self,
        host: &std::sync::Arc<crate::servers::torrent::TorrentHost>,
    ) -> crate::servers::torrent::Config {
        crate::servers::torrent::Config {
            info_hash: self.info_hash.clone(),
            host: host.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TorrentUpload {
    #[default]
    WhileActive,
    Limited,
    Off,
}

pub const TORRENT_UPLOAD_LIMIT_KIB: u32 = 128;

impl TorrentUpload {
    pub const ALL: [TorrentUpload; 3] = [
        TorrentUpload::WhileActive,
        TorrentUpload::Limited,
        TorrentUpload::Off,
    ];

    pub fn engine(self) -> torrent::Upload {
        match self {
            TorrentUpload::WhileActive => torrent::Upload::WhileActive,
            TorrentUpload::Limited => torrent::Upload::Limited(
                std::num::NonZeroU32::new(TORRENT_UPLOAD_LIMIT_KIB).unwrap(),
            ),
            TorrentUpload::Off => torrent::Upload::Off,
        }
    }
}

pub const PLAYLIST_SYNC_INTERVAL_CHOICES: [u32; 4] = [15, 30, 60, 360];
pub const PLAYLIST_SYNC_INTERVAL_DEFAULT: u32 = 30;

fn default_playlist_sync_interval() -> u32 {
    PLAYLIST_SYNC_INTERVAL_DEFAULT
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaylistSyncSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_playlist_sync_interval")]
    pub interval_minutes: u32,
    #[serde(default)]
    pub sources: Vec<String>,
    #[serde(default)]
    pub scope: crate::servers::PlaylistScope,
}

impl Default for PlaylistSyncSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            interval_minutes: PLAYLIST_SYNC_INTERVAL_DEFAULT,
            sources: Vec::new(),
            scope: crate::servers::PlaylistScope::default(),
        }
    }
}

impl PlaylistSyncSettings {
    pub fn clamped_interval_minutes(&self) -> u32 {
        self.interval_minutes.clamp(15, 360)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceState {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default, with = "sealed_session")]
    pub session: Option<scrobble::Session>,
    #[serde(default = "default_true")]
    pub send_loves: bool,
}

impl Default for ServiceState {
    fn default() -> Self {
        Self {
            enabled: true,
            session: None,
            send_loves: true,
        }
    }
}

mod sealed_session {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    struct Stored {
        #[serde(with = "secret_store::serde_string")]
        key: String,
        name: String,
    }

    pub fn serialize<S: Serializer>(
        session: &Option<scrobble::Session>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        session
            .as_ref()
            .map(|session| Stored {
                key: session.key.clone(),
                name: session.name.clone(),
            })
            .serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<scrobble::Session>, D::Error> {
        Ok(
            Option::<Stored>::deserialize(deserializer)?.map(|stored| scrobble::Session {
                key: stored.key,
                name: stored.name,
            }),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListenBrainzState {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default, with = "secret_store::serde_string")]
    pub token: String,
    #[serde(default)]
    pub user: String,
    #[serde(default = "default_listenbrainz_root")]
    pub api_root: String,
}

impl Default for ListenBrainzState {
    fn default() -> Self {
        Self {
            enabled: true,
            token: String::new(),
            user: String::new(),
            api_root: default_listenbrainz_root(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CsvLogState {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScrobbleSettings {
    #[serde(default)]
    pub lastfm: ServiceState,
    #[serde(default)]
    pub librefm: ServiceState,
    #[serde(default)]
    pub listenbrainz: ListenBrainzState,
    #[serde(default)]
    pub csv_log: CsvLogState,
    #[serde(default = "default_true")]
    pub first_artist_only: bool,
    #[serde(default)]
    pub servers: std::collections::BTreeMap<String, ServerReporting>,
    #[serde(default)]
    pub rewrite: scrobble::RewriteConfig,
}

impl Default for ScrobbleSettings {
    fn default() -> Self {
        Self {
            lastfm: ServiceState::default(),
            librefm: ServiceState::default(),
            listenbrainz: ListenBrainzState::default(),
            csv_log: CsvLogState::default(),
            first_artist_only: true,
            servers: std::collections::BTreeMap::new(),
            rewrite: scrobble::RewriteConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ServerReporting {
    #[serde(default)]
    pub plays: bool,
    #[serde(default)]
    pub likes: bool,
}

impl ScrobbleSettings {
    pub fn server(&self, key: &str) -> ServerReporting {
        self.servers.get(key).copied().unwrap_or_default()
    }

    pub fn server_mut(&mut self, key: &str) -> &mut ServerReporting {
        self.servers.entry(key.to_string()).or_default()
    }
}

fn default_listenbrainz_root() -> String {
    scrobble::LISTENBRAINZ_ROOT.to_string()
}

pub const UNLIMITED_CACHE_GB: u32 = 100 * 1024;
pub const NETWORK_CACHE_CHOICES_GB: [u32; 7] = [1, 2, 4, 8, 16, 32, UNLIMITED_CACHE_GB];

pub fn subsonic_remote(server: &SubsonicServer) -> RemoteServer {
    RemoteServer {
        uri: server.source_uri(),
        name: server.normalized_url(),
        config: RemoteConfig::Subsonic(server.config()),
    }
}

pub fn jellyfin_remote(server: &JellyfinServer) -> RemoteServer {
    RemoteServer {
        uri: server.source_uri(),
        name: server.normalized_url(),
        config: RemoteConfig::Jellyfin(server.config()),
    }
}

pub fn dlna_remote(server: &DlnaServer) -> RemoteServer {
    RemoteServer {
        uri: server.source_uri(),
        name: server.name.clone(),
        config: RemoteConfig::Dlna(server.config()),
    }
}

pub fn torrent_remote(source: &TorrentSource, host: &Arc<TorrentHost>) -> RemoteServer {
    RemoteServer {
        uri: source.source_uri(),
        name: source.name.clone(),
        config: RemoteConfig::Torrent(source.config(host)),
    }
}

pub fn spotify_remote(account: &SpotifyAccount, youtube: &[YouTubeMusicAccount]) -> RemoteServer {
    let youtube = youtube
        .first()
        .map(YouTubeMusicAccount::config)
        .unwrap_or_default();
    RemoteServer {
        uri: account.source_uri(),
        name: account.title(),
        config: RemoteConfig::Spotify(account.config(youtube)),
    }
}

pub fn youtube_music_remote(account: &YouTubeMusicAccount) -> RemoteServer {
    RemoteServer {
        uri: account.source_uri(),
        name: account.title(),
        config: RemoteConfig::YouTubeMusic(account.config()),
    }
}

pub struct Configured<'a> {
    pub subsonic: &'a [SubsonicServer],
    pub jellyfin: &'a [JellyfinServer],
    pub dlna: &'a [DlnaServer],
    pub torrents: &'a [TorrentSource],
    pub spotify: &'a [SpotifyAccount],
    pub youtube_music: &'a [YouTubeMusicAccount],
}

pub fn configured_servers(
    configured: Configured<'_>,
    host: &Arc<TorrentHost>,
) -> Vec<RemoteServer> {
    configured
        .subsonic
        .iter()
        .map(subsonic_remote)
        .chain(configured.jellyfin.iter().map(jellyfin_remote))
        .chain(configured.dlna.iter().map(dlna_remote))
        .chain(
            configured
                .torrents
                .iter()
                .map(|source| torrent_remote(source, host)),
        )
        .chain(
            configured
                .spotify
                .iter()
                .map(|account| spotify_remote(account, configured.youtube_music)),
        )
        .chain(configured.youtube_music.iter().map(youtube_music_remote))
        .collect()
}
