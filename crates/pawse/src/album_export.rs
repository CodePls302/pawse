use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{App, AppContext, Context, Entity, ParentElement, Styled, Subscription, Window, px};
use gpui_component::{
    WindowExt,
    button::Button,
    dialog::{Cancel, DialogFooter},
    notification::Notification,
    v_flex,
};
use music_library::Track;

use crate::cache_fill::FillProgress;
use crate::library_service::LibraryEvent;
use crate::localization::tr;
use crate::services::{LibraryEventsBus, Services};
use crate::settings_store::SettingsStore;
pub use online::export::{AlbumMeta, has_remote};
use online::export::{ExportPlan, place, plan, write_cover};

struct Job {
    progress: FillProgress,
    cancel: Arc<AtomicBool>,
}

pub struct AlbumExport {
    jobs: HashMap<i64, Job>,
    done: HashSet<i64>,
    _catalog_subscription: Subscription,
}

impl AlbumExport {
    pub fn create(library_event_bus: &Entity<LibraryEventsBus>, cx: &mut App) -> Entity<Self> {
        let bus = library_event_bus.clone();
        cx.new(|cx| Self {
            jobs: HashMap::new(),
            done: HashSet::new(),
            _catalog_subscription: cx.subscribe(
                &bus,
                |this: &mut Self, _, event: &LibraryEvent, cx| {
                    if matches!(event, LibraryEvent::CatalogChanged) && !this.done.is_empty() {
                        this.done.clear();
                        cx.notify();
                    }
                },
            ),
        })
    }

    pub fn progress(&self, album_id: i64) -> Option<FillProgress> {
        self.jobs.get(&album_id).map(|job| job.progress)
    }

    pub fn is_done(&self, album_id: i64) -> bool {
        self.done.contains(&album_id)
    }

    fn start(
        &mut self,
        album_id: i64,
        plan: ExportPlan,
        root: PathBuf,
        cover: Option<Vec<u8>>,
        cx: &mut Context<Self>,
    ) {
        if plan.entries.is_empty() || self.jobs.contains_key(&album_id) {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.jobs.insert(
            album_id,
            Job {
                progress: FillProgress {
                    done_bytes: 0,
                    total_bytes: plan.total(),
                },
                cancel: cancel.clone(),
            },
        );
        cx.notify();
        let media = cx.global::<Services>().remote_media.clone();
        let hold = cx.global::<Services>().library.hold_rescans();
        cx.spawn(async move |this, cx| {
            let mut placed = 0usize;
            let mut failure: Option<String> = None;
            for entry in plan.entries {
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                let size = entry.size;
                let media = media.clone();
                let root = root.clone();
                let stop = cancel.clone();
                let result = net_runtime::unblock(move || {
                    place(&media, &entry, &root, &|| stop.load(Ordering::Acquire))
                })
                .await;
                match result {
                    Ok(()) => placed += 1,
                    Err(e) => {
                        log::warn!("moving to the library failed: {e}");
                        failure.get_or_insert(e);
                    }
                }
                let alive = this.update(cx, |this, cx| {
                    if let Some(job) = this.jobs.get_mut(&album_id) {
                        job.progress.done_bytes += size;
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    return;
                }
            }
            let album_dir = root.join(&plan.dir);
            if placed > 0
                && let Some(cover) = cover
            {
                cx.background_spawn(async move { write_cover(&album_dir, &cover) })
                    .await;
            }
            let cancelled = cancel.load(Ordering::Acquire);
            drop(hold);
            let _ = this.update(cx, |this, cx| {
                this.jobs.remove(&album_id);
                if failure.is_none() && !cancelled {
                    this.done.insert(album_id);
                }
                cx.notify();
            });
            cx.update(|cx| {
                if placed > 0 {
                    let folders = cx.global::<SettingsStore>().music_folders().to_vec();
                    let services = cx.global::<Services>();
                    services.library.request_rescan(folders, false, false);
                    let fill = services.cache_fill.clone();
                    fill.update(cx, |fill, cx| fill.cache_changed(cx));
                }
                if cancelled {
                    return;
                }
                let notification = match failure {
                    Some(error) => Notification::error(tr().album_to_local_failed(&error)),
                    None => Notification::success(
                        tr().album_to_local_done(&root.join(&plan.dir).to_string_lossy()),
                    ),
                };
                notify(notification, cx);
            });
        })
        .detach();
    }
}

fn notify(notification: Notification, cx: &mut App) {
    let Some(handle) = crate::main_window(cx) else {
        return;
    };
    let _ = handle.update(cx, |_, window, cx| {
        window.push_notification(notification, cx);
    });
}

pub fn request(meta: AlbumMeta, tracks: Vec<Track>, window: &mut Window, cx: &mut App) {
    let export = cx.global::<Services>().album_export.clone();
    if let Some(job) = export.read(cx).jobs.get(&meta.id) {
        job.cancel.store(true, Ordering::Release);
        return;
    }
    let folders = cx.global::<SettingsStore>().music_folders().to_vec();
    match folders.as_slice() {
        [] => {}
        [root] => start(&export, meta, tracks, root.clone(), cx),
        _ => choose_folder(export, meta, tracks, folders, window, cx),
    }
}

fn start(
    export: &Entity<AlbumExport>,
    meta: AlbumMeta,
    tracks: Vec<Track>,
    root: PathBuf,
    cx: &mut App,
) {
    let library = cx.global::<Services>().library.clone();
    let export = export.clone();
    cx.spawn(async move |cx| {
        let album_id = meta.id;
        let (plan, cover) = cx
            .background_spawn(async move { plan(&*library.repo(), &meta, &tracks) })
            .await;
        cx.update(|cx| {
            export.update(cx, |export, cx| {
                export.start(album_id, plan, root, cover, cx)
            })
        });
    })
    .detach();
}

fn choose_folder(
    export: Entity<AlbumExport>,
    meta: AlbumMeta,
    tracks: Vec<Track>,
    folders: Vec<PathBuf>,
    window: &mut Window,
    cx: &mut App,
) {
    let tracks = Arc::new(tracks);
    window.open_dialog(cx, move |dialog, _window, _cx| {
        let choices = folders.iter().enumerate().map(|(ix, folder)| {
            let export = export.clone();
            let meta = meta.clone();
            let tracks = tracks.clone();
            let root = folder.clone();
            Button::new(("album-to-local-folder", ix))
                .w_full()
                .label(folder.to_string_lossy().into_owned())
                .on_click(move |_, window, cx| {
                    start(&export, meta.clone(), (*tracks).clone(), root.clone(), cx);
                    window.close_dialog(cx);
                })
        });
        dialog
            .overlay_closable(false)
            .close_button(false)
            .w(px(520.))
            .title(tr().album_to_local_pick_title.clone())
            .child(v_flex().gap_2().children(choices))
            .footer(
                DialogFooter::new().child(
                    Button::new("album-to-local-cancel")
                        .label(tr().cancel.clone())
                        .on_click(|_, window, cx| window.dispatch_action(Box::new(Cancel), cx)),
                ),
            )
    });
}
