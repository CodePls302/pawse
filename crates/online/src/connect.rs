//! Checking a sign-in before it becomes an account. Everything here blocks.

use std::sync::Arc;
use std::time::Duration;

use crate::accounts::{
    DlnaServer, JellyfinServer, SpotifyAccount, SubsonicServer, TorrentSource, TorrentUpload,
};
use crate::paths;
use crate::servers::torrent::TorrentHost;
use crate::servers::{self, RemoteConfig, RemoteError};

const RESOLVE_TIMEOUT: Duration = Duration::from_secs(120);
const IDLE_UNLOAD: Duration = Duration::from_secs(15 * 60);
const WORK_LIMIT_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// An address typed without a scheme is a server on the local network.
pub fn server_url(text: &str) -> String {
    let text = text.trim();
    if text.contains("://") {
        text.to_string()
    } else {
        format!("http://{text}")
    }
}

fn new_device_id(url: &str, username: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let seed = format!("{url}\n{username}\n{nanos}\n{}", std::process::id());
    format!(
        "pawse-{}",
        &music_library::sha256_hex(seed.as_bytes())[..32]
    )
}

pub fn jellyfin(url: &str, username: &str, password: &str) -> Result<JellyfinServer, RemoteError> {
    let device_id = new_device_id(url, username);
    let config = servers::authenticate_jellyfin(url, username, password, &device_id)?;
    RemoteConfig::Jellyfin(config.clone()).client().ping()?;
    Ok(JellyfinServer {
        url: config.url,
        username: username.to_string(),
        user_id: config.user_id,
        token: config.token,
        device_id: config.device_id,
    })
}

pub fn subsonic(server: &SubsonicServer) -> Result<(), RemoteError> {
    RemoteConfig::Subsonic(server.config()).client().ping()
}

pub fn dlna(device: dlna::Device) -> Result<DlnaServer, RemoteError> {
    let server = DlnaServer {
        udn: device.udn,
        location: device.location,
        name: device.name,
    };
    RemoteConfig::Dlna(server.config()).client().ping()?;
    Ok(server)
}

pub fn torrent_host(upload: TorrentUpload) -> Arc<TorrentHost> {
    let config = torrent::Config {
        work_dir: paths::cache().join("torrent"),
        state_dir: paths::data().join("torrents"),
        upload: upload.engine(),
        idle_unload: IDLE_UNLOAD,
        work_limit_bytes: WORK_LIMIT_BYTES,
        network: torrent::Network::Public,
    };
    TorrentHost::new(config)
}

pub fn parse_magnet(text: &str) -> Option<torrent::Input> {
    let text = text.trim();
    let is_magnet = text
        .get(..8)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("magnet:?"));
    if is_magnet && text.len() > 8 {
        return Some(torrent::Input::Magnet(text.to_string()));
    }
    let bare = text.len() == 40 && text.bytes().all(|b| b.is_ascii_hexdigit())
        || text.len() == 32 && text.bytes().all(|b| b.is_ascii_alphanumeric());
    bare.then(|| torrent::Input::Magnet(format!("magnet:?xt=urn:btih:{text}")))
}

/// Fetches what a magnet link or a file describes; needs peers for a magnet link.
pub fn torrent(host: &TorrentHost, input: torrent::Input) -> Result<TorrentSource, RemoteError> {
    if let Some(reason) = host.held() {
        return Err(RemoteError::Unreachable(reason));
    }
    let _state = host.state_lock();
    let meta = host
        .engine()
        .ok_or_else(|| torrent::Error::Other("torrents are unavailable".into()))
        .and_then(|engine| engine.resolve(input, RESOLVE_TIMEOUT))
        .map_err(servers::torrent::error)?;
    Ok(TorrentSource {
        info_hash: meta.info_hash,
        name: meta.name,
    })
}

pub fn valid_client_id(text: &str) -> bool {
    (16..=64).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Keeps a finished sign-in: its tokens in the sealed token file, the rest in the account.
pub fn spotify(
    client_id: String,
    account: &spotify::Account,
) -> Result<SpotifyAccount, spotify::Error> {
    spotify::save_account(account, &servers::spotify::token_file(&account.user_id))?;
    Ok(SpotifyAccount {
        client_id,
        user_id: account.user_id.clone(),
        display_name: account.display_name.clone(),
    })
}

/// The accounts a browser's cookies are signed in to, with the cookie header to keep.
pub fn youtube_accounts(
    jar: &youtube_music::Jar,
) -> Result<(Vec<youtube_music::Account>, String), youtube_music::Error> {
    if !jar.signed_in() {
        return Err(youtube_music::Error::Auth);
    }
    let cookie = jar.header();
    let accounts = youtube_music::Client::new(&youtube_music::Config {
        cookie: cookie.clone(),
        ..Default::default()
    })
    .accounts()?;
    Ok((accounts, cookie))
}

pub fn confirms_youtube_choice(
    picked: &youtube_music::Account,
    verified: &youtube_music::Account,
    choices: &[youtube_music::Account],
) -> bool {
    // The Music menu may omit both handle and email. A shared display name
    // alone cannot tell us which of two Google accounts answered.
    picked.matches_identity(verified)
        && !choices
            .iter()
            .any(|other| !picked.matches_identity(other) && other.matches_identity(verified))
}

/// Fetches the visitor session a first song would otherwise wait for.
pub fn warm_up(cookie: Option<&str>) {
    let jar = cookie.map(youtube_music::Jar::parse).unwrap_or_default();
    if let Err(e) = youtube_music::streams().prepare_for(&jar) {
        log::warn!("YouTube Music playback warmup failed: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn magnets_and_bare_hashes_are_accepted_and_anything_else_is_not() {
        assert_eq!(
            parse_magnet("  magnet:?xt=urn:btih:ABC&dn=x "),
            Some(torrent::Input::Magnet(
                "magnet:?xt=urn:btih:ABC&dn=x".into()
            ))
        );
        let hex = "c00e22aab66c00c9cc85a0c98ee202b78b39dbcc";
        assert_eq!(
            parse_magnet(hex),
            Some(torrent::Input::Magnet(format!("magnet:?xt=urn:btih:{hex}")))
        );
        assert_eq!(parse_magnet("https://example.com/a.torrent"), None);
        assert_eq!(parse_magnet(""), None);
        assert_eq!(parse_magnet("magnet:?"), None);
        assert_eq!(parse_magnet("日本語の曲名"), None);
        assert_eq!(parse_magnet("mag日本"), None);
    }

    #[test]
    fn youtube_selection_rejects_another_account_and_ambiguous_names() {
        let unnamed = youtube_music::Account {
            name: "Alex".into(),
            ..Default::default()
        };
        let primary = youtube_music::Account {
            handle: Some("@first".into()),
            ..unnamed.clone()
        };
        let second = youtube_music::Account {
            auth_user: 1,
            handle: Some("@second".into()),
            ..unnamed.clone()
        };
        let choices = [primary.clone(), second.clone()];
        assert!(confirms_youtube_choice(&second, &second, &choices));
        assert!(!confirms_youtube_choice(&second, &primary, &choices));
        assert!(!confirms_youtube_choice(&second, &unnamed, &choices));
    }

    #[test]
    fn client_ids_are_plain_alphanumeric_tokens() {
        assert!(valid_client_id("0123456789abcdef0123456789abcdef"));
        assert!(!valid_client_id(""));
        assert!(!valid_client_id("short"));
        assert!(!valid_client_id("0123456789abcdef 0123456789abcdef"));
        assert!(!valid_client_id("https://open.spotify.com/x"));
    }
}
