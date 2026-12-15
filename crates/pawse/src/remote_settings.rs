use gpui::{
    AnyElement, App, AppContext, Entity, Hsla, IntoElement, ParentElement, SharedString, Styled,
    Window, div, prelude::FluentBuilder, px, svg,
};
use gpui_component::{
    Disableable, Icon, Sizable, WindowExt,
    button::{Button, ButtonVariants},
    dialog::{Cancel, Confirm, DialogFooter},
    h_flex,
    input::{Input, InputState},
    v_flex,
};
use ui_components::settings::{SettingField, SettingGroup, SettingItem};

use crate::library_sources::{ConnectState, LibrarySources, ServerStatus};
use crate::localization::tr;
use std::sync::Arc;

use crate::servers::torrent::TorrentHost;
use crate::servers::{RemoteConfig, RemoteServer, ServerKind};
use crate::services::Services;
use crate::settings_store::{
    DlnaServer, JellyfinServer, SettingsStore, SpotifyAccount, SubsonicServer, TorrentSource,
    YouTubeMusicAccount, notify_save_error,
};
use crate::theme_colors::Colors;

const OFFLINE_RETRY: std::time::Duration = std::time::Duration::from_secs(60);
pub(crate) const COUNT_COLUMN: f32 = 110.;
const PEERS_COLUMN: f32 = 120.;
pub(crate) const ICON_SIZE: f32 = 16.;
const ROW_BG_ALPHA: f32 = 0.4;
const ROW_BUTTON_MATCH: f32 = 0.05;

#[derive(Clone)]
pub struct ServerInputs {
    pub url: Entity<InputState>,
    pub username: Entity<InputState>,
    pub password: Entity<InputState>,
}

impl ServerInputs {
    pub fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            url: cx.new(|cx| InputState::new(window, cx).placeholder(tr().server_url.clone())),
            username: cx
                .new(|cx| InputState::new(window, cx).placeholder(tr().server_username.clone())),
            password: cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder(tr().server_password.clone())
            }),
        }
    }

    pub fn read(&self, cx: &App) -> Option<(String, String, String)> {
        let url = self.url.read(cx).value().trim().to_string();
        let username = self.username.read(cx).value().trim().to_string();
        let password = self.password.read(cx).value().to_string();
        if url.is_empty() || username.is_empty() {
            return None;
        }
        let url = if url.contains("://") {
            url
        } else {
            format!("http://{url}")
        };
        Some((url, username, password))
    }

    pub fn clear(&self, window: &mut Window, cx: &mut App) {
        for input in [&self.url, &self.username, &self.password] {
            input.update(cx, |state, cx| state.set_value("", window, cx));
        }
    }
}

pub type Connect = fn(Entity<LibrarySources>, ServerInputs, &mut Window, &mut App);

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

impl<'a> Configured<'a> {
    pub fn from_store(store: &'a SettingsStore) -> Self {
        Self {
            subsonic: store.subsonic_servers(),
            jellyfin: store.jellyfin_servers(),
            dlna: store.dlna_servers(),
            torrents: store.torrent_sources(),
            spotify: store.spotify_accounts(),
            youtube_music: store.youtube_music_accounts(),
        }
    }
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

pub fn has_servers(store: &SettingsStore) -> bool {
    !store.subsonic_servers().is_empty()
        || !store.jellyfin_servers().is_empty()
        || !store.dlna_servers().is_empty()
        || !store.torrent_sources().is_empty()
        || !store.spotify_accounts().is_empty()
        || !store.youtube_music_accounts().is_empty()
}

pub fn has_playlist_import_sources(store: &SettingsStore) -> bool {
    !store.subsonic_servers().is_empty()
        || !store.jellyfin_servers().is_empty()
        || !store.spotify_accounts().is_empty()
        || !store.youtube_music_accounts().is_empty()
}

pub fn playlist_import_servers(cx: &App) -> Vec<RemoteServer> {
    remote_servers(cx)
        .into_iter()
        .filter(|server| server.kind().imports_playlists())
        .collect()
}

pub fn remote_servers(cx: &App) -> Vec<RemoteServer> {
    let store = cx.global::<SettingsStore>();
    configured_servers(
        Configured::from_store(store),
        &cx.global::<Services>().torrents,
    )
}

pub fn reconcile_sources(cx: &mut App) -> bool {
    let servers = remote_servers(cx);
    let services = cx.global::<Services>();
    let (configs, changed) = services.library.reconcile_remote(&servers);
    services.remote_media.set_servers(configs);
    changed
}

pub fn apply_remote_sources(cx: &mut App) {
    if reconcile_sources(cx) {
        cx.global::<Services>()
            .library
            .refresh_after_source_change();
    }
}

pub fn sync_all(cx: &mut App) {
    apply_remote_sources(cx);
    let servers = remote_servers(cx);
    cx.global::<Services>().library.sync_remote(servers);
}

pub fn sync_offline(cx: &mut App) {
    let servers = remote_servers(cx);
    cx.global::<Services>().library.sync_offline_remote(servers);
}

pub fn watch_offline_servers(cx: &mut App) {
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(OFFLINE_RETRY).await;
            cx.update(sync_offline);
        }
    })
    .detach();
}

pub fn refresh_playlist(playlist_id: i64, cx: &mut App) {
    let all = playlist_import_servers(cx);
    let playlist = cx
        .global::<Services>()
        .library
        .playlists()
        .into_iter()
        .find(|p| p.id == playlist_id);
    let candidates = match playlist {
        Some(ref p) if p.source_id.is_some() => all,
        _ => {
            let selected = cx.global::<SettingsStore>().playlist_sync().sources.clone();
            let preferred: Vec<RemoteServer> = all
                .iter()
                .filter(|server| selected.contains(&server.key()))
                .cloned()
                .collect();
            if preferred.is_empty() { all } else { preferred }
        }
    };
    cx.global::<Services>()
        .library
        .refresh_playlist(playlist_id, candidates);
}

pub fn sync_tracked_playlists_now(cx: &mut App) {
    apply_remote_sources(cx);
    let sync = cx.global::<SettingsStore>().playlist_sync().clone();
    if sync.sources.is_empty() {
        return;
    }
    let servers: Vec<RemoteServer> = playlist_import_servers(cx)
        .into_iter()
        .filter(|server| sync.sources.contains(&server.key()))
        .collect();
    let library = &cx.global::<Services>().library;
    for server in servers {
        library.sync_tracked_playlists(server, sync.scope, true, true);
    }
}

fn sync_tracked_playlists_periodic(cx: &mut App) {
    let sync = cx.global::<SettingsStore>().playlist_sync().clone();
    if !sync.enabled || sync.sources.is_empty() {
        return;
    }
    let library = &cx.global::<Services>().library;
    let summaries = library.sources();
    let servers: Vec<RemoteServer> = playlist_import_servers(cx)
        .into_iter()
        .filter(|server| sync.sources.contains(&server.key()))
        .filter(|server| {
            // Skip servers currently marked offline; watch_offline_servers will bring them back.
            summaries
                .iter()
                .find(|s| s.kind == server.kind().as_str() && s.enabled && s.uri == server.uri)
                .is_none_or(|s| s.available)
        })
        .collect();
    for server in servers {
        library.sync_tracked_playlists(server, sync.scope, true, false);
    }
}

pub fn on_remote_sync_finished(key: &str, cx: &mut App) {
    let sync = cx.global::<SettingsStore>().playlist_sync().clone();
    if !sync.enabled || !sync.sources.iter().any(|s| s == key) {
        return;
    }
    let Some(server) = playlist_import_servers(cx)
        .into_iter()
        .find(|server| server.key() == key)
    else {
        return;
    };
    cx.global::<Services>()
        .library
        .sync_tracked_playlists(server, sync.scope, false, false);
}

pub fn watch_playlist_sync(cx: &mut App) {
    const CHECK_TICK: std::time::Duration = std::time::Duration::from_secs(60);
    cx.spawn(async move |cx| {
        let mut last_run = std::time::Instant::now();
        loop {
            cx.background_executor().timer(CHECK_TICK).await;
            let should_run = cx.update(|cx| {
                let sync = cx.global::<SettingsStore>().playlist_sync();
                if !sync.enabled || sync.sources.is_empty() {
                    return false;
                }
                let interval =
                    std::time::Duration::from_secs(u64::from(sync.clamped_interval_minutes()) * 60);
                last_run.elapsed() >= interval
            });
            if should_run {
                last_run = std::time::Instant::now();
                cx.update(sync_tracked_playlists_periodic);
            }
        }
    })
    .detach();
}

pub fn set_connecting(
    sources: &Entity<LibrarySources>,
    kind: ServerKind,
    state: ConnectState,
    cx: &mut App,
) {
    sources.update(cx, |sources, cx| {
        sources.set_connect_state(kind, state);
        cx.notify();
    });
}

pub fn server_moved(config: &RemoteConfig, cx: &mut App) {
    match cx.global_mut::<SettingsStore>().update_server(config) {
        Ok(true) => apply_remote_sources(cx),
        Ok(false) => {}
        Err(e) => notify_save_error(cx, e),
    }
}

pub fn added(server: RemoteServer, cx: &mut App) {
    apply_remote_sources(cx);
    crate::scrobble_bridge::apply_settings(cx);
    cx.global::<Services>().library.sync_remote(vec![server]);
}

fn remove_server(server: &RemoteServer, cx: &mut App) {
    let removed = cx
        .global_mut::<SettingsStore>()
        .remove_server(server.kind(), &server.uri);
    if let Err(e) = removed {
        notify_save_error(cx, e);
    }
    apply_remote_sources(cx);
    crate::scrobble_bridge::apply_settings(cx);
    let client = server.config.client();
    net_runtime::handle().spawn_blocking(move || client.forget());
}

fn confirm_remove_server(server: RemoteServer, window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, _window, _cx| {
        let server = server.clone();
        dialog
            .overlay_closable(false)
            .close_button(false)
            .title(tr().remove_server_confirm_title.clone())
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("cancel")
                            .label(tr().cancel.clone())
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(Cancel), cx)),
                    )
                    .child(
                        Button::new("ok")
                            .label(tr().remove.clone())
                            .primary()
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(Confirm { secondary: false }), cx)
                            }),
                    ),
            )
            .on_ok(move |_, _, cx| {
                remove_server(&server, cx);
                true
            })
    });
}

struct Ids {
    browse: &'static str,
    sync: &'static str,
    scrobbling: &'static str,
    remove: &'static str,
    connect: &'static str,
}

fn ids(kind: ServerKind) -> Ids {
    match kind {
        ServerKind::Jellyfin => Ids {
            browse: "jellyfin-browse",
            sync: "jellyfin-sync",
            scrobbling: "jellyfin-scrobbling",
            remove: "jellyfin-remove",
            connect: "jellyfin-connect",
        },
        ServerKind::Subsonic => Ids {
            browse: "subsonic-browse",
            sync: "subsonic-sync",
            scrobbling: "subsonic-scrobbling",
            remove: "subsonic-remove",
            connect: "subsonic-connect",
        },
        ServerKind::Dlna => Ids {
            browse: "dlna-browse",
            sync: "dlna-sync",
            scrobbling: "dlna-scrobbling",
            remove: "dlna-remove",
            connect: "dlna-connect",
        },
        ServerKind::Torrent => Ids {
            browse: "torrent-browse",
            sync: "torrent-sync",
            scrobbling: "torrent-scrobbling",
            remove: "torrent-remove",
            connect: "torrent-add",
        },
        ServerKind::Spotify => Ids {
            browse: "spotify-browse",
            sync: "spotify-sync",
            scrobbling: "spotify-scrobbling",
            remove: "spotify-remove",
            connect: "spotify-connect",
        },
        ServerKind::YouTubeMusic => Ids {
            browse: "ytmusic-browse",
            sync: "ytmusic-sync",
            scrobbling: "ytmusic-scrobbling",
            remove: "ytmusic-remove",
            connect: "ytmusic-connect",
        },
    }
}

fn row_merges_with_buttons(cx: &App) -> bool {
    let row = Colors::background(cx).blend(Colors::muted(cx));
    Colors::distance(row, Colors::secondary(cx)) < ROW_BUTTON_MATCH
}

pub(crate) fn row_colors(cx: &App) -> (Hsla, Hsla) {
    let background = if row_merges_with_buttons(cx) {
        Colors::muted(cx).opacity(ROW_BG_ALPHA)
    } else {
        Colors::muted(cx)
    };
    (background, Colors::border(cx))
}

pub fn server_list(state: &LibrarySources, kind: ServerKind, cx: &App) -> Option<AnyElement> {
    let ids = ids(kind);
    let muted_fg = Colors::muted_foreground(cx);
    let (row_bg, row_border) = row_colors(cx);
    let mut list = v_flex().gap_2().w_full();
    let mut empty = true;
    for (ix, row) in state.remote(kind).enumerate() {
        empty = false;
        let status_color = match row.status {
            ServerStatus::Online => Colors::primary(cx),
            ServerStatus::Offline => Colors::danger(cx),
            ServerStatus::Syncing => muted_fg,
        };
        let syncing = row.status == ServerStatus::Syncing;
        let for_sync = row.server.clone();
        let for_remove = row.server.clone();
        let web_url = row.server.config.web_url().map(str::to_string);
        list = list.child(
            v_flex()
                .gap_1()
                .px_3()
                .py_2()
                .rounded(px(6.))
                .bg(row_bg)
                .border_1()
                .border_color(row_border)
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            svg()
                                .flex_shrink_0()
                                .path(match kind {
                                    ServerKind::Torrent => "icons/torrent.svg",
                                    ServerKind::Spotify | ServerKind::YouTubeMusic => {
                                        "icons/headphones.svg"
                                    }
                                    ServerKind::Subsonic
                                    | ServerKind::Jellyfin
                                    | ServerKind::Dlna => "icons/devices.svg",
                                })
                                .size(px(ICON_SIZE))
                                .text_color(muted_fg),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_sm()
                                .text_color(Colors::foreground(cx))
                                .child(row.title.clone()),
                        )
                        .when_some(web_url, |row, url| {
                            row.child(
                                Button::new((ids.browse, ix))
                                    .small()
                                    .icon(Icon::default().path("icons/external-link.svg"))
                                    .tooltip(tr().open_in_browser.clone())
                                    .on_click(move |_, _, cx| cx.open_url(&url)),
                            )
                        })
                        .when(kind.manual_sync(), |row| {
                            row.child(
                                Button::new((ids.sync, ix))
                                    .small()
                                    .icon(Icon::default().path("icons/refresh.svg"))
                                    .tooltip(tr().server_sync.clone())
                                    .loading(syncing)
                                    .disabled(syncing)
                                    .on_click(move |_, _, cx| {
                                        apply_remote_sources(cx);
                                        cx.global::<Services>()
                                            .library
                                            .sync_remote(vec![for_sync.clone()]);
                                    }),
                            )
                        })
                        .when(kind.imports_favorites(), |row| {
                            row.child(
                                Button::new((ids.scrobbling, ix))
                                    .small()
                                    .label(tr().server_scrobbling_link.clone())
                                    .on_click(|_, window, cx| {
                                        window.dispatch_action(
                                            Box::new(crate::settings_view::OpenScrobblingSettings),
                                            cx,
                                        );
                                    }),
                            )
                        })
                        .child(
                            Button::new((ids.remove, ix))
                                .small()
                                .label(tr().remove.clone())
                                .on_click(move |_, window, cx| {
                                    confirm_remove_server(for_remove.clone(), window, cx);
                                }),
                        ),
                )
                .child(
                    h_flex()
                        .w_full()
                        .pl(px(ICON_SIZE + 8.))
                        .items_center()
                        .text_sm()
                        .text_color(muted_fg)
                        .child(
                            div()
                                .min_w(px(0.))
                                .w(px(COUNT_COLUMN))
                                .child(row.count_label.clone()),
                        )
                        .when(kind.has_peers(), |line| {
                            line.child(
                                div()
                                    .min_w(px(0.))
                                    .w(px(PEERS_COLUMN))
                                    .children(row.peers_label.clone()),
                            )
                        })
                        .child(div().flex_1())
                        .child(
                            h_flex()
                                .flex_shrink_0()
                                .gap_1p5()
                                .items_center()
                                .child(div().size(px(8.)).rounded_full().bg(status_color))
                                .child(
                                    div()
                                        .text_color(status_color)
                                        .child(row.status_label.clone()),
                                ),
                        ),
                )
                .children(row.message.clone().map(|message| {
                    div()
                        .min_w(px(0.))
                        .max_w_full()
                        .text_xs()
                        .text_color(muted_fg)
                        .child(message)
                })),
        );
    }
    (!empty).then(|| list.into_any_element())
}

fn server_form(
    sources: &Entity<LibrarySources>,
    kind: ServerKind,
    inputs: &ServerInputs,
    connect: Connect,
    cx: &App,
) -> AnyElement {
    let state = sources.read(cx).connect_state(kind);
    let sources = sources.clone();
    let for_connect = inputs.clone();
    v_flex()
        .gap_2()
        .child(
            h_flex()
                .flex_wrap()
                .gap_2()
                .child(
                    div()
                        .flex_shrink_0()
                        .w(px(260.))
                        .child(Input::new(&inputs.url).small()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .w(px(150.))
                        .child(Input::new(&inputs.username).small()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .w(px(150.))
                        .child(Input::new(&inputs.password).small().mask_toggle()),
                )
                .child(
                    Button::new(ids(kind).connect)
                        .small()
                        .label(tr().server_connect.clone())
                        .loading(state.connecting)
                        .disabled(state.connecting)
                        .on_click(move |_, window, cx| {
                            connect(sources.clone(), for_connect.clone(), window, cx);
                        }),
                ),
        )
        .when_some(state.error, |form, error| {
            form.child(
                div()
                    .min_w(px(0.))
                    .max_w_full()
                    .text_xs()
                    .text_color(Colors::danger(cx))
                    .child(error),
            )
        })
        .into_any_element()
}

pub fn server_group(
    kind: ServerKind,
    description: Option<SharedString>,
    sources: Entity<LibrarySources>,
    inputs: ServerInputs,
    connect: Connect,
) -> SettingGroup {
    let item = SettingItem::unlabeled(SettingField::render(move |_window, cx: &mut App| {
        let list = server_list(sources.read(cx), kind, cx);
        let form = server_form(&sources, kind, &inputs, connect, cx);
        v_flex().gap_3().w_full().children(list).child(form)
    }));
    let item = match description {
        Some(description) => item.description(description),
        None => item,
    };
    SettingGroup::new()
        .title(SharedString::from(kind.title()))
        .item(item)
}
