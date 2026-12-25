use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{App, Context, Entity, ParentElement, Window, div, px};
use gpui_component::{
    Disableable, WindowExt,
    button::{Button, ButtonVariants},
    dialog::{Cancel, Confirm, DialogFooter},
};
use music_library::Track;

use crate::localization::tr;
use crate::services::Services;
use crate::settings_store::SettingsStore;
pub use online::fill::{FillPlan, FillProgress, has_missing, missing_files, plan};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FillTarget {
    Album(i64),
    Artist(i64),
}

struct Job {
    progress: FillProgress,
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct CacheFill {
    jobs: HashMap<FillTarget, Job>,
    revision: u64,
}

impl CacheFill {
    pub fn progress(&self, target: FillTarget) -> Option<FillProgress> {
        self.jobs.get(&target).map(|job| job.progress)
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn cache_changed(&mut self, cx: &mut Context<Self>) {
        self.revision += 1;
        cx.notify();
    }

    pub fn cancel(&mut self, target: FillTarget) {
        if let Some(job) = self.jobs.get(&target) {
            job.cancel.store(true, Ordering::Release);
        }
    }

    fn start(&mut self, target: FillTarget, files: Vec<(PathBuf, u64)>, cx: &mut Context<Self>) {
        if files.is_empty() || self.jobs.contains_key(&target) {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.jobs.insert(
            target,
            Job {
                progress: FillProgress {
                    done_bytes: 0,
                    total_bytes: files.iter().map(|(_, size)| size).sum(),
                },
                cancel: cancel.clone(),
            },
        );
        cx.notify();
        let media = cx.global::<Services>().remote_media.clone();
        cx.spawn(async move |this, cx| {
            for (path, size) in files {
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                let media = media.clone();
                let stop = cancel.clone();
                let fetched = net_runtime::unblock(move || {
                    media.resolve(&path, &|| stop.load(Ordering::Acquire))
                })
                .await;
                if let Err(e) = fetched {
                    log::warn!("saving to the cache failed: {e}");
                }
                let alive = this.update(cx, |this, cx| {
                    if let Some(job) = this.jobs.get_mut(&target) {
                        job.progress.done_bytes += size;
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.jobs.remove(&target);
                this.revision += 1;
                cx.notify();
            });
        })
        .detach();
    }
}

pub fn request(target: FillTarget, tracks: Vec<Track>, window: &mut Window, cx: &mut App) {
    let fill = cx.global::<Services>().cache_fill.clone();
    if fill.read(cx).progress(target).is_some() {
        fill.update(cx, |fill, _| fill.cancel(target));
        return;
    }
    let plan = {
        let services = cx.global::<Services>();
        plan(&tracks, &services.remote_media, &*services.library.repo())
    };
    let limit = cx.global::<SettingsStore>().network_cache_bytes();
    let fitting = plan.fitting(limit);
    if fitting == plan.files.len() {
        start(&fill, target, plan.entries(fitting), cx);
    } else {
        confirm(fill, target, plan, fitting, limit, window, cx);
    }
}

fn start(fill: &Entity<CacheFill>, target: FillTarget, files: Vec<(PathBuf, u64)>, cx: &mut App) {
    fill.update(cx, |fill, cx| fill.start(target, files, cx));
}

fn confirm(
    fill: Entity<CacheFill>,
    target: FillTarget,
    plan: FillPlan,
    fitting: usize,
    limit: u64,
    window: &mut Window,
    cx: &mut App,
) {
    let message = tr().cache_fill_too_big(
        &tr().size(plan.total()),
        &tr().size(limit),
        fitting,
        plan.files.len(),
    );
    let files = plan.entries(fitting);
    window.open_dialog(cx, move |dialog, _window, _cx| {
        let files = files.clone();
        let fill = fill.clone();
        dialog
            .overlay_closable(false)
            .close_button(false)
            .w(px(520.))
            .title(tr().cache_fill_too_big_title.clone())
            .child(div().child(message.clone()))
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("cache-fill-cancel")
                            .label(tr().cancel.clone())
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(Cancel), cx)),
                    )
                    .child(
                        Button::new("cache-fill-ok")
                            .label(tr().cache_fill_part.clone())
                            .primary()
                            .disabled(fitting == 0)
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(Confirm { secondary: false }), cx)
                            }),
                    ),
            )
            .on_ok(move |_, _, cx| {
                start(&fill, target, files.clone(), cx);
                true
            })
    });
}
