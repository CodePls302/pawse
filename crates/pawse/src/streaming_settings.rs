use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::{
    AnyWindowHandle, App, AppContext, ClipboardItem, Entity, ParentElement, SharedString, Styled,
    Window, div, prelude::FluentBuilder, px,
};
use gpui_component::{
    Disableable, Sizable, WindowExt,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputState},
    notification::Notification,
    v_flex,
};
use ui_components::settings::{SettingField, SettingGroup, SettingItem};
use ui_resources::i18n::streaming_strings;

use crate::library_sources::{ConnectState, LibrarySources, YouTubeAccountChoices, describe_error};
use crate::localization::tr;
use crate::remote_settings::{
    added, server_list, set_connecting, spotify_remote, youtube_music_remote,
};
use crate::servers::{RemoteError, ServerKind};
use crate::settings_store::{
    SettingsStore, SpotifyAccount, YouTubeMusicAccount, notify_save_error,
};
use crate::theme_colors::Colors;

const LOGIN_TIMEOUT: Duration = Duration::from_secs(5 * 60);

static SPOTIFY_CANCEL: AtomicBool = AtomicBool::new(false);

#[derive(Clone)]
pub struct StreamingInputs {
    pub spotify_client_id: Entity<InputState>,
    pub youtube_cookie: Entity<InputState>,
}

impl StreamingInputs {
    pub fn new(window: &mut Window, cx: &mut App) -> Self {
        let strings = streaming_strings();
        Self {
            spotify_client_id: cx.new(|cx| {
                InputState::new(window, cx).placeholder(strings.spotify_client_id.clone())
            }),
            youtube_cookie: cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder(strings.youtube_cookie.clone())
            }),
        }
    }
}

fn connecting(sources: &Entity<LibrarySources>, kind: ServerKind, cx: &mut App) {
    set_connecting(
        sources,
        kind,
        ConnectState {
            connecting: true,
            error: None,
        },
        cx,
    );
}

fn failed(sources: &Entity<LibrarySources>, kind: ServerKind, error: SharedString, cx: &mut App) {
    set_connecting(
        sources,
        kind,
        ConnectState {
            connecting: false,
            error: Some(error),
        },
        cx,
    );
}

fn spotify_error(error: spotify::Error) -> SharedString {
    match error {
        spotify::Error::Auth => describe_error(&RemoteError::Auth),
        other => other.to_string().into(),
    }
}

fn prepare_playback(cookie: Option<String>) {
    net_runtime::handle().spawn_blocking(move || {
        let jar = cookie
            .as_deref()
            .map(youtube_music::Jar::parse)
            .unwrap_or_default();
        if let Err(e) = youtube_music::streams().prepare_for(&jar) {
            log::warn!("YouTube Music playback warmup failed: {e}");
        }
    });
}

pub fn prepare_on_start(cx: &App) {
    let store = cx.global::<SettingsStore>();
    if !store.spotify_accounts().is_empty() || !store.youtube_music_accounts().is_empty() {
        let cookie = store
            .youtube_music_accounts()
            .first()
            .map(|account| account.cookie.clone());
        prepare_playback(cookie);
    }
}

fn valid_client_id(text: &str) -> bool {
    (16..=64).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn connect_spotify(
    sources: Entity<LibrarySources>,
    inputs: StreamingInputs,
    window: &mut Window,
    cx: &mut App,
) {
    let client_id = inputs.spotify_client_id.read(cx).value().trim().to_string();
    if !valid_client_id(&client_id) {
        failed(
            &sources,
            ServerKind::Spotify,
            streaming_strings().spotify_fill_client_id.clone(),
            cx,
        );
        return;
    }
    SPOTIFY_CANCEL.store(false, Ordering::Relaxed);
    connecting(&sources, ServerKind::Spotify, cx);
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        let id = client_id.clone();
        let begun = net_runtime::unblock(move || spotify::begin_login(&id)).await;
        let pending = match begun {
            Ok(pending) => pending,
            Err(e) => {
                cx.update(|cx| failed(&sources, ServerKind::Spotify, spotify_error(e), cx));
                return;
            }
        };
        let url = pending.url().to_string();
        cx.update(|cx| cx.open_url(&url));
        let result = net_runtime::unblock(move || {
            let cancelled = || SPOTIFY_CANCEL.load(Ordering::Relaxed);
            let account = pending.finish(LOGIN_TIMEOUT, &cancelled)?;
            if cancelled() {
                return Err(spotify::Error::Server(
                    "Spotify sign-in was cancelled".into(),
                ));
            }
            let token_file = crate::servers::spotify::token_file(&account.user_id);
            spotify::save_account(&account, &token_file).map(|()| account)
        })
        .await;
        cx.update(|cx| {
            let account = match result {
                Ok(account) => account,
                Err(_) if SPOTIFY_CANCEL.load(Ordering::Relaxed) => {
                    set_connecting(&sources, ServerKind::Spotify, ConnectState::default(), cx);
                    return;
                }
                Err(e) => {
                    failed(&sources, ServerKind::Spotify, spotify_error(e), cx);
                    return;
                }
            };
            set_connecting(&sources, ServerKind::Spotify, ConnectState::default(), cx);
            let stored = SpotifyAccount {
                client_id,
                user_id: account.user_id.clone(),
                display_name: account.display_name.clone(),
            };
            if let Err(e) = cx
                .global_mut::<SettingsStore>()
                .add_spotify_account(stored.clone())
            {
                notify_save_error(cx, e);
            }
            let youtube = cx
                .global::<SettingsStore>()
                .youtube_music_accounts()
                .to_vec();
            let cookie = youtube.first().map(|a| a.cookie.clone());
            added(spotify_remote(&stored, &youtube), cx);
            prepare_playback(cookie);
            let input = inputs.spotify_client_id.clone();
            let _ = handle.update(cx, |_, window, cx| {
                input.update(cx, |state, cx| state.set_value("", window, cx));
            });
        });
    })
    .detach();
}

fn youtube_import_error(
    error: youtube_music::Error,
    browser: Option<youtube_music::Browser>,
) -> SharedString {
    let chromium = browser.filter(|browser| browser.is_chromium());
    match error {
        // Chrome 127+ on Windows encrypts cookies with a key only Chrome can
        // use, so yt-dlp reads the rows but cannot decrypt them: no sign-in.
        youtube_music::Error::Auth if cfg!(windows) && chromium.is_some() => format!(
            "Could not read a YouTube sign-in from {name}. On Windows, {name} encrypts its cookies so other apps can't use them. Import from a Firefox-based browser (Firefox, Floorp, Zen…), or paste the Cookie header below.",
            name = chromium.map_or("", |b| b.title()),
        )
        .into(),
        youtube_music::Error::Auth => streaming_strings().youtube_not_signed_in.clone(),
        youtube_music::Error::Server(message)
            if chromium.is_some()
                && message.to_ascii_lowercase().contains("could not copy") =>
        {
            let name = chromium.map_or("", |b| b.title());
            let mut text = format!(
                "{name} keeps its cookies locked while it is open. Quit {name} completely (including from the system tray) and try again"
            );
            if cfg!(windows) {
                text.push_str(&format!(
                    ". On Windows, newer {name} versions also encrypt cookies so other apps can't read them; if it still fails, import from a Firefox-based browser or paste the Cookie header below."
                ));
            } else {
                text.push_str(", or paste the Cookie header below.");
            }
            text.into()
        }
        youtube_music::Error::Server(message)
            if browser == Some(youtube_music::Browser::Safari)
                && (message.to_ascii_lowercase().contains("operation not permitted")
                    || message.to_ascii_lowercase().contains("permission denied")) =>
        {
            "Safari cookies require Full Disk Access for Pawse in System Settings → Privacy & Security, or paste the Cookie header below.".into()
        }
        other => other.to_string().into(),
    }
}

fn set_youtube_choices(
    sources: &Entity<LibrarySources>,
    choices: Option<YouTubeAccountChoices>,
    cx: &mut App,
) {
    sources.update(cx, |state, cx| {
        state.set_youtube_choices(choices);
        cx.notify();
    });
}

fn save_youtube_account(
    sources: &Entity<LibrarySources>,
    inputs: &StreamingInputs,
    account: youtube_music::Account,
    cookie: String,
    browser: Option<youtube_music::Browser>,
    handle: AnyWindowHandle,
    cx: &mut App,
) {
    set_connecting(
        sources,
        ServerKind::YouTubeMusic,
        ConnectState::default(),
        cx,
    );
    set_youtube_choices(sources, None, cx);
    let warm_cookie = cookie.clone();
    let stored = YouTubeMusicAccount {
        name: account.name,
        handle: account.handle,
        cookie,
        browser: browser.map(|browser| browser.as_str().to_string()),
        auth_user: account.auth_user,
        page_id: account.page_id,
    };
    if let Err(e) = cx
        .global_mut::<SettingsStore>()
        .add_youtube_music_account(stored.clone())
    {
        notify_save_error(cx, e);
    }
    added(youtube_music_remote(&stored), cx);
    prepare_playback(Some(warm_cookie));
    let input = inputs.youtube_cookie.clone();
    let _ = handle.update(cx, |_, window, cx| {
        input.update(cx, |state, cx| state.set_value("", window, cx));
    });
}

fn finish_youtube(
    sources: Entity<LibrarySources>,
    jar: Result<youtube_music::Jar, youtube_music::Error>,
    browser: Option<youtube_music::Browser>,
    cx: &mut App,
) {
    cx.spawn(async move |cx| {
        let checked = net_runtime::unblock(move || {
            let jar = jar?;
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
        })
        .await;
        cx.update(|cx| {
            let (accounts, cookie) = match checked {
                Ok(found) => found,
                Err(e) => {
                    failed(
                        &sources,
                        ServerKind::YouTubeMusic,
                        youtube_import_error(e, browser),
                        cx,
                    );
                    return;
                }
            };
            set_connecting(
                &sources,
                ServerKind::YouTubeMusic,
                ConnectState::default(),
                cx,
            );
            set_youtube_choices(
                &sources,
                Some(YouTubeAccountChoices {
                    cookie,
                    browser,
                    accounts,
                }),
                cx,
            );
        });
    })
    .detach();
}

fn confirms_youtube_choice(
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

fn select_youtube_account(
    sources: Entity<LibrarySources>,
    inputs: StreamingInputs,
    picked: youtube_music::Account,
    cookie: String,
    browser: Option<youtube_music::Browser>,
    window: &mut Window,
    cx: &mut App,
) {
    connecting(&sources, ServerKind::YouTubeMusic, cx);
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        let config = youtube_music::Config {
            cookie: cookie.clone(),
            auth_user: picked.auth_user,
            page_id: picked.page_id.clone(),
        };
        let checked =
            net_runtime::unblock(move || youtube_music::Client::new(&config).account()).await;
        cx.update(|cx| match checked {
            Ok(mut account) => {
                let confirmed = sources.read(cx).youtube_choices().is_some_and(|choices| {
                    confirms_youtube_choice(&picked, &account, &choices.accounts)
                });
                if !confirmed {
                    failed(
                        &sources,
                        ServerKind::YouTubeMusic,
                        streaming_strings().youtube_wrong_account.clone(),
                        cx,
                    );
                    return;
                }
                account.handle = account.handle.or(picked.handle);
                save_youtube_account(&sources, &inputs, account, cookie, browser, handle, cx);
            }
            Err(e) => {
                failed(
                    &sources,
                    ServerKind::YouTubeMusic,
                    youtube_import_error(e, browser),
                    cx,
                );
            }
        });
    })
    .detach();
}

fn import_youtube(sources: Entity<LibrarySources>, browser: youtube_music::Browser, cx: &mut App) {
    set_youtube_choices(&sources, None, cx);
    connecting(&sources, ServerKind::YouTubeMusic, cx);
    cx.spawn(async move |cx| {
        let jar = net_runtime::unblock(move || {
            youtube_music::streams()
                .tool()
                .import_browser_cookies(browser)
        })
        .await;
        cx.update(|cx| {
            finish_youtube(sources, jar, Some(browser), cx);
        });
    })
    .detach();
}

fn paste_youtube(sources: Entity<LibrarySources>, inputs: StreamingInputs, cx: &mut App) {
    let text = inputs.youtube_cookie.read(cx).value().to_string();
    let jar = youtube_music::Jar::parse(&text);
    if !jar.signed_in() {
        failed(
            &sources,
            ServerKind::YouTubeMusic,
            streaming_strings().youtube_fill_cookie.clone(),
            cx,
        );
        return;
    }
    set_youtube_choices(&sources, None, cx);
    connecting(&sources, ServerKind::YouTubeMusic, cx);
    finish_youtube(sources, Ok(jar), None, cx);
}

fn error_line(error: Option<SharedString>, cx: &App) -> Option<gpui::AnyElement> {
    use gpui::IntoElement;
    error.map(|error| {
        div()
            .min_w(px(0.))
            .max_w_full()
            .text_xs()
            .text_color(Colors::danger(cx))
            .child(error)
            .into_any_element()
    })
}

pub fn spotify_group(sources: Entity<LibrarySources>, inputs: StreamingInputs) -> SettingGroup {
    let strings = streaming_strings();
    SettingGroup::new()
        .title(SharedString::from(ServerKind::Spotify.title()))
        .item(
            SettingItem::unlabeled(SettingField::render(move |_window, cx: &mut App| {
                let strings = streaming_strings();
                let list = server_list(sources.read(cx), ServerKind::Spotify, cx);
                let state = sources.read(cx).connect_state(ServerKind::Spotify);
                let for_connect = sources.clone();
                let for_inputs = inputs.clone();
                let muted = Colors::muted_foreground(cx);
                let form = v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(muted)
                                    .child(strings.spotify_redirect.clone()),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_family("monospace")
                                    .child(spotify::REDIRECT_URI),
                            )
                            .child(
                                Button::new("spotify-copy-redirect")
                                    .small()
                                    .label(strings.spotify_copy_redirect.clone())
                                    .on_click(|_, window, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            spotify::REDIRECT_URI.to_string(),
                                        ));
                                        window.push_notification(
                                            Notification::success(tr().copied_to_clipboard.clone()),
                                            cx,
                                        );
                                    }),
                            )
                            .child(
                                Button::new("spotify-dashboard")
                                    .small()
                                    .label(strings.spotify_dashboard.clone())
                                    .on_click(|_, _, cx| cx.open_url(spotify::DASHBOARD_URL)),
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .w(px(300.))
                                    .child(Input::new(&inputs.spotify_client_id).small()),
                            )
                            .child(
                                Button::new("spotify-connect")
                                    .small()
                                    .primary()
                                    .label(strings.spotify_connect.clone())
                                    .loading(state.connecting)
                                    .disabled(state.connecting)
                                    .on_click(move |_, window, cx| {
                                        connect_spotify(
                                            for_connect.clone(),
                                            for_inputs.clone(),
                                            window,
                                            cx,
                                        );
                                    }),
                            )
                            .when(state.connecting, |row| {
                                row.child(
                                    Button::new("spotify-cancel")
                                        .small()
                                        .label(strings.spotify_cancel.clone())
                                        .on_click(|_, _, _| {
                                            SPOTIFY_CANCEL.store(true, Ordering::Relaxed);
                                        }),
                                )
                            }),
                    )
                    .when(state.connecting, |form| {
                        form.child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child(strings.spotify_waiting.clone()),
                        )
                    })
                    .children(error_line(state.error, cx));
                v_flex().gap_3().w_full().children(list).child(form)
            }))
            .description(strings.spotify_desc.clone()),
        )
        .item(SettingItem::unlabeled(SettingField::render(
            |_window, cx: &mut App| {
                div()
                    .text_xs()
                    .text_color(Colors::muted_foreground(cx))
                    .child(streaming_strings().playback_note.clone())
            },
        )))
}

pub fn youtube_music_group(
    sources: Entity<LibrarySources>,
    inputs: StreamingInputs,
) -> SettingGroup {
    let strings = streaming_strings();
    SettingGroup::new()
        .title(SharedString::from(ServerKind::YouTubeMusic.title()))
        .item(
            SettingItem::unlabeled(SettingField::render(move |_window, cx: &mut App| {
                let strings = streaming_strings();
                let list = server_list(sources.read(cx), ServerKind::YouTubeMusic, cx);
                let state = sources.read(cx).connect_state(ServerKind::YouTubeMusic);
                let muted = Colors::muted_foreground(cx);
                let browsers = youtube_music::Browser::all().iter().enumerate().fold(
                    h_flex().flex_wrap().gap_2().items_center().child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child(strings.youtube_import_from.clone()),
                    ),
                    |row, (ix, &browser)| {
                        let sources = sources.clone();
                        row.child(
                            Button::new(("ytmusic-browser", ix))
                                .small()
                                .label(browser.title())
                                .disabled(state.connecting)
                                .on_click(move |_, _, cx| {
                                    import_youtube(sources.clone(), browser, cx);
                                }),
                        )
                    },
                );
                let choices = sources.read(cx).youtube_choices().cloned();
                let chooser = choices.map(|choices| {
                    let cancel_sources = sources.clone();
                    let single = choices.accounts.len() == 1;
                    let buttons = choices.accounts.into_iter().enumerate().fold(
                        h_flex().flex_wrap().gap_2().items_center(),
                        |row, (ix, account)| {
                            let sources = sources.clone();
                            let inputs = inputs.clone();
                            let cookie = choices.cookie.clone();
                            let browser = choices.browser;
                            let label = account.label();
                            row.child(
                                Button::new(("ytmusic-account", ix))
                                    .small()
                                    .primary()
                                    .label(label)
                                    .disabled(state.connecting)
                                    .on_click(move |_, window, cx| {
                                        select_youtube_account(
                                            sources.clone(),
                                            inputs.clone(),
                                            account.clone(),
                                            cookie.clone(),
                                            browser,
                                            window,
                                            cx,
                                        );
                                    }),
                            )
                        },
                    );
                    v_flex()
                        .gap_1p5()
                        .child(div().text_sm().text_color(muted).child(if single {
                            strings.youtube_single_account.clone()
                        } else {
                            strings.youtube_choose_account.clone()
                        }))
                        .child(
                            buttons.child(
                                Button::new("ytmusic-choose-cancel")
                                    .small()
                                    .label(strings.spotify_cancel.clone())
                                    .disabled(state.connecting)
                                    .on_click(move |_, _, cx| {
                                        set_connecting(
                                            &cancel_sources,
                                            ServerKind::YouTubeMusic,
                                            ConnectState::default(),
                                            cx,
                                        );
                                        set_youtube_choices(&cancel_sources, None, cx);
                                    }),
                            ),
                        )
                });
                let for_paste = sources.clone();
                let for_inputs = inputs.clone();
                let form = v_flex()
                    .gap_2()
                    .child(browsers)
                    .children(chooser)
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                div().flex_shrink_0().w(px(300.)).child(
                                    Input::new(&inputs.youtube_cookie).small().mask_toggle(),
                                ),
                            )
                            .child(
                                Button::new("ytmusic-connect")
                                    .small()
                                    .label(strings.youtube_connect.clone())
                                    .loading(state.connecting)
                                    .disabled(state.connecting)
                                    .on_click(move |_, _, cx| {
                                        paste_youtube(for_paste.clone(), for_inputs.clone(), cx);
                                    }),
                            ),
                    )
                    .when(state.connecting, |form| {
                        form.child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child(strings.youtube_preparing.clone()),
                        )
                    })
                    .children(error_line(state.error, cx));
                v_flex().gap_3().w_full().children(list).child(form)
            }))
            .description(strings.youtube_desc.clone()),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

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
