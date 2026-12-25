use gpui::{App, Entity, SharedString};

use crate::localization::tr;
use crate::scrobble_settings::ScrobbleUiState;
use crate::services::Services;
use crate::settings_store::SettingsStore;
pub use online::loved::ImportSource;
use online::loved::Loved;

pub fn start(cx: &mut App, ui: Entity<ScrobbleUiState>, source: ImportSource) {
    let settings = cx.global::<SettingsStore>().scrobble().clone();
    if !online::loved::is_signed_in(&settings, source) {
        return;
    }
    let library = cx.global::<Services>().library.clone();

    ui.update(cx, |state, cx| {
        state.import_busy = Some(source);
        state.import_result = None;
        cx.notify();
    });

    cx.spawn(async move |cx| {
        let outcome = net_runtime::unblock(move || {
            online::loved::collect(&*library.repo(), &settings, source)
                .unwrap_or_else(|| Ok(Loved::default()))
        })
        .await;

        let Loved {
            total,
            found,
            to_like,
        } = match outcome {
            Ok(outcome) => outcome,
            Err(e) => {
                cx.update(|cx| {
                    ui.update(cx, |state, cx| {
                        state.import_busy = None;
                        state.import_result = Some((source, SharedString::from(format!("{e:#}"))));
                        cx.notify();
                    })
                });
                return;
            }
        };

        cx.update(|cx| {
            let stored = cx.global::<Services>().library.like_many(to_like);
            ui.update(cx, |state, cx| {
                state.import_busy = None;
                let text = match stored {
                    Ok(()) => SharedString::from(tr().scrobble_import_result(found, total)),
                    Err(e) => SharedString::from(format!("{e}")),
                };
                state.import_result = Some((source, text));
                cx.notify();
            })
        });
    })
    .detach();
}
