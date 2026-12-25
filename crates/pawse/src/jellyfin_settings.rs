use gpui::{App, Entity, Window};
use ui_components::settings::SettingGroup;

use crate::library_sources::{ConnectState, LibrarySources, describe_error};
use crate::localization::tr;
use crate::remote_settings::{ServerInputs, added, server_group, set_connecting};
use crate::servers::ServerKind;
use crate::settings_store::{SettingsStore, jellyfin_remote, notify_save_error};

fn connect(
    sources: Entity<LibrarySources>,
    inputs: ServerInputs,
    window: &mut Window,
    cx: &mut App,
) {
    let Some((url, username, password)) = inputs.read(cx) else {
        set_connecting(
            &sources,
            ServerKind::Jellyfin,
            ConnectState {
                connecting: false,
                error: Some(tr().server_fill_fields.clone()),
            },
            cx,
        );
        return;
    };
    set_connecting(
        &sources,
        ServerKind::Jellyfin,
        ConnectState {
            connecting: true,
            error: None,
        },
        cx,
    );
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        let result =
            net_runtime::unblock(move || online::connect::jellyfin(&url, &username, &password))
                .await;
        cx.update(|cx| {
            let server = match result {
                Ok(server) => server,
                Err(e) => {
                    set_connecting(
                        &sources,
                        ServerKind::Jellyfin,
                        ConnectState {
                            connecting: false,
                            error: Some(describe_error(&e)),
                        },
                        cx,
                    );
                    return;
                }
            };
            set_connecting(&sources, ServerKind::Jellyfin, ConnectState::default(), cx);
            if let Err(e) = cx
                .global_mut::<SettingsStore>()
                .add_jellyfin_server(server.clone())
            {
                notify_save_error(cx, e);
            }
            added(jellyfin_remote(&server), cx);
            let _ = handle.update(cx, |_, window, cx| inputs.clear(window, cx));
        });
    })
    .detach();
}

pub fn jellyfin_group(sources: Entity<LibrarySources>, inputs: ServerInputs) -> SettingGroup {
    server_group(ServerKind::Jellyfin, None, sources, inputs, connect)
}
