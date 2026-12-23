use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::FluentBuilder;
use gpui::{
    Animation, AnimationExt, AnyElement, App, AppContext, ClickEvent, Context, Div, Entity,
    FocusHandle, FontWeight, InteractiveElement, IntoElement, MouseButton, MouseMoveEvent,
    ParentElement, Render, RenderImage, SharedString, Stateful, StatefulInteractiveElement, Styled,
    Subscription, Task, Window, WindowControlArea, canvas, div, ease_out_quint, px, svg,
};
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, v_flex};
use ui_components::cyber;

use super::lyrics_line::{Around, LyricsLine};
use crate::cover_art_cache::drop_atlas_tile;
use crate::cover_mode_view::{FullCoverSource, cover_layer};
use crate::cover_skin::CoverSkin;
use crate::cover_volume::{self, CoverVolume};
use crate::keyboard_shortcuts::{
    MINI_CONTEXT, NextTrack, PlayPause, PreviousTrack, SeekBackward, SeekForward, VolumeDown,
    VolumeUp,
};
use crate::library_service::LibraryEvent;
use crate::localization::tr;
use crate::next_button::NextButton;
use crate::play_button::PlayButton;
use crate::playback_status::StatusChanged;
use crate::playlist_popup::PlaylistPopup;
use crate::prev_button::PrevButton;
use crate::queue_view::QueueView;
use crate::services::Services;
use crate::settings_store::{SettingsStore, notify_save_error};
use crate::theme_colors::Colors;
use crate::track_progress_slider::TrackProgressSlider;
use crate::volume::{VOLUME_STEP, Volume};
use crate::window_placement::{self, Slot};

const PAD: f32 = 10.;
const GAP: f32 = 12.;
const ROW_GAP: f32 = 8.;
const STRIP_RADIUS: f32 = 6.;
const COVER_LAYOUT_MIN_H: f32 = 200.;
const TRANSPORT_W: f32 = 36. * 3. + 8. * 2.;
const CONTROL_SIZE: f32 = 30.;
const CONTROL_ICON: f32 = 20.;
const SIDE_GROUP_W: f32 = (CONTROL_SIZE + 4.) * 2. + cover_volume::ICON_SIZE;
const CHROME_SIZE: f32 = 26.;
const CHROME_ICON: f32 = 16.;
const SCRIM: f32 = 0.82;
const SHOW_DELAY: Duration = Duration::from_millis(90);
const HIDE_DELAY: Duration = Duration::from_millis(350);
const QUEUE_SLIDE: Duration = Duration::from_millis(220);
const LYRIC_SLIDE: Duration = Duration::from_millis(320);

struct Headline {
    id: i64,
    title: SharedString,
    artists: SharedString,
    cover_art_id: Option<i64>,
    path: String,
    liked: bool,
}

pub struct MiniPlayer {
    focus_handle: FocusHandle,
    play_button: Entity<PlayButton>,
    prev_button: Entity<PrevButton>,
    next_button: Entity<NextButton>,
    progress: Entity<TrackProgressSlider>,
    volume: Entity<Volume>,
    cover_volume: Entity<CoverVolume>,
    lyrics: Entity<LyricsLine>,
    lyrics_on: bool,
    queue: Option<Entity<QueueView>>,
    queue_open: bool,
    queue_closing: bool,
    queue_seq: usize,
    _queue_task: Option<Task<()>>,
    playlist_popup: Entity<PlaylistPopup>,
    track: Option<Headline>,
    thumb: Option<Arc<RenderImage>>,
    full: Option<Arc<RenderImage>>,
    full_wanted: bool,
    full_tried: Option<i64>,
    _full_task: Option<Task<()>>,
    remote_task: Option<Task<()>>,
    remote_wanted: bool,
    pointer_over: bool,
    hover_raw: bool,
    hovered: bool,
    _hover_task: Option<Task<()>>,
    on_top: bool,
    can_pin: bool,
    should_move: bool,
    _cover_skin: Entity<CoverSkin>,
    _subscriptions: Vec<Subscription>,
}

impl MiniPlayer {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        let volume = cx.new(|cx| Volume::new(window, cx));
        let cover_volume = cx.new(|cx| CoverVolume::new(volume.clone(), window, cx).fit_window());
        let lyrics = cx.new(LyricsLine::new);
        let services = cx.global::<Services>();
        let playback_status = services.playback_status.clone();
        let library_event_bus = services.library_event_bus.clone();

        let subscriptions = vec![
            cx.subscribe(
                &playback_status,
                |this: &mut Self, status, event: &StatusChanged, cx| {
                    let track_id = status.read(cx).track_id();
                    if event.track_changed || track_id != this.track.as_ref().map(|t| t.id) {
                        this.populate(cx);
                    }
                },
            ),
            cx.subscribe(
                &library_event_bus,
                |this: &mut Self, _, event: &LibraryEvent, cx| {
                    if matches!(
                        event,
                        LibraryEvent::CatalogChanged | LibraryEvent::TagsSaved
                    ) {
                        this.populate(cx);
                    } else if let Some((ids, liked)) = event.liked_update()
                        && let Some(track) = this.track.as_mut()
                        && ids.contains(&track.id)
                    {
                        track.liked = liked;
                        cx.notify();
                    }
                },
            ),
            cx.observe_global::<SettingsStore>(|_, cx| cx.notify()),
            cx.observe(&lyrics, |_, _, cx| cx.notify()),
            cx.observe(&cover_volume, |_, _, cx| cx.notify()),
            cx.observe_window_bounds(window, |_, window, cx| {
                window_placement::remember(window, Slot::Mini, cx);
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.focus_handle.focus(window, cx);
                }
            }),
            cx.on_focus_lost(window, |this, window, cx| {
                this.focus_handle.focus(window, cx);
            }),
        ];

        #[cfg(target_os = "windows")]
        crate::media_bridge::bind_window(crate::media_bridge::window_hwnd(window), cx);

        let can_pin = window_level::supported(&*window);
        let on_top = can_pin && cx.global::<SettingsStore>().mini_player_on_top();
        window.on_next_frame(move |window, _| {
            let limits = super::size_limits(window);
            if let Err(err) = window_level::set_size_limits(&*window, limits, window.scale_factor())
            {
                log::debug!("mini player: no size limits: {err}");
            }
            if on_top && let Err(err) = window_level::set_always_on_top(&*window, true) {
                log::warn!("mini player: keep on top failed: {err}");
            }
        });

        let mut this = Self {
            focus_handle,
            play_button: cx.new(|cx| PlayButton::new(window, cx)),
            prev_button: cx.new(|cx| PrevButton::new(window, cx)),
            next_button: cx.new(|cx| NextButton::new(window, cx)),
            progress: cx.new(|cx| TrackProgressSlider::new(window, cx)),
            volume,
            cover_volume,
            lyrics,
            lyrics_on: super::lyrics_shown(cx),
            queue: None,
            queue_open: false,
            queue_closing: false,
            queue_seq: 0,
            _queue_task: None,
            playlist_popup: cx.new(|cx| PlaylistPopup::new(window, cx)),
            track: None,
            thumb: None,
            full: None,
            full_wanted: false,
            full_tried: None,
            _full_task: None,
            remote_task: None,
            remote_wanted: false,
            pointer_over: false,
            hover_raw: false,
            hovered: false,
            _hover_task: None,
            on_top,
            can_pin,
            should_move: false,
            _cover_skin: crate::cover_skin::shared(cx),
            _subscriptions: subscriptions,
        };
        this.populate(cx);
        this
    }

    fn populate(&mut self, cx: &mut Context<Self>) {
        let services = cx.global::<Services>();
        let current = services
            .playback_queue
            .borrow()
            .current_track()
            .map(|track| {
                (
                    track.id,
                    track.title.clone(),
                    track.cover_art_id,
                    track.path.clone(),
                    track.liked,
                )
            });
        let Some((id, title, cover_art_id, path, liked)) = current else {
            self.track = None;
            self.thumb = None;
            self.release_full(cx);
            cx.notify();
            return;
        };
        let artists = services
            .library
            .unique_track_artists(id)
            .into_iter()
            .map(|(_, name)| name)
            .collect::<Vec<_>>()
            .join(", ");
        let (cache, library) = (services.cover_art_cache.clone(), services.library.clone());
        let thumb = cache.borrow_mut().get_large(cover_art_id, &library, cx);
        if self.track.as_ref().map(|t| t.cover_art_id) != Some(cover_art_id) {
            self.release_full(cx);
        }
        self.thumb = thumb;
        self.track = Some(Headline {
            id,
            title: title.into(),
            artists: artists.into(),
            cover_art_id,
            path,
            liked,
        });
        cx.notify();
    }

    fn want_full(&mut self, wanted: bool, cx: &mut Context<Self>) {
        if self.full_wanted != wanted {
            self.full_wanted = wanted;
            if !wanted {
                self.release_full(cx);
            }
        }
        let cover = self.track.as_ref().and_then(|t| t.cover_art_id);
        if wanted && self.full.is_none() && cover.is_some() && self.full_tried != cover {
            self.load_full(cx);
        }
    }

    fn release_full(&mut self, cx: &mut Context<Self>) {
        self.full_tried = None;
        self._full_task = None;
        if let Some(old) = self.full.take() {
            drop_atlas_tile(old, cx);
        }
    }

    fn load_full(&mut self, cx: &mut Context<Self>) {
        self._full_task = None;
        let Some(track) = self.track.as_ref() else {
            return;
        };
        let Some(id) = track.cover_art_id else {
            return;
        };
        let path = track.path.clone();
        self.full_tried = Some(id);
        let source = FullCoverSource::of(id, cx);
        let is_remote = source.is_remote();
        if is_remote && self.remote_task.is_some() {
            self.remote_wanted = true;
            return;
        }
        let load = source.load(Some(path), cx);
        let task = cx.spawn(async move |this, cx| {
            let loaded = load.await;
            let _ = this.update(cx, |this, cx| {
                if is_remote {
                    this.remote_task = None;
                } else {
                    this._full_task = None;
                }
                let current = this.track.as_ref().and_then(|t| t.cover_art_id) == Some(id);
                if let Some((image, _)) = loaded
                    && current
                    && this.full_wanted
                    && this.full.is_none()
                {
                    this.full = Some(image);
                    cx.notify();
                }
                if is_remote
                    && std::mem::take(&mut this.remote_wanted)
                    && this.full_wanted
                    && this.full.is_none()
                {
                    this.load_full(cx);
                }
            });
        });
        if is_remote {
            self.remote_task = Some(task);
        } else {
            self._full_task = Some(task);
        }
    }

    fn set_pointer_over(&mut self, over: bool, cx: &mut Context<Self>) {
        if self.pointer_over != over {
            self.pointer_over = over;
            cx.notify();
        }
    }

    fn track_hover(&mut self, raw: bool, cx: &mut Context<Self>) {
        if raw == self.hover_raw {
            return;
        }
        self.hover_raw = raw;
        let delay = if raw { SHOW_DELAY } else { HIDE_DELAY };
        self._hover_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |this, cx| {
                if this.hover_raw == raw && this.hovered != raw {
                    this.hovered = raw;
                    cx.notify();
                }
            });
        }));
    }

    fn toggle_lyrics(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let on = !self.lyrics_on;
        self.lyrics_on = on;
        super::set_lyrics_shown(on, cx);
        self.lyrics
            .update(cx, |lyrics, cx| lyrics.set_enabled(on, cx));
        cx.notify();
    }

    fn toggle_queue(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.queue_open {
            self.close_queue(cx);
            return;
        }
        let queue = match &self.queue {
            Some(queue) => queue.clone(),
            None => {
                let view = cx.weak_entity();
                let close: Rc<dyn Fn(&mut App)> = Rc::new(move |cx: &mut App| {
                    let _ = view.update(cx, |this, cx| this.close_queue(cx));
                });
                let queue = cx.new(|cx| QueueView::new(window, cx).for_mini_player(close));
                self.queue = Some(queue.clone());
                queue
            }
        };
        queue.update(cx, |queue, _| queue.set_visible(true));
        self.queue_open = true;
        self.queue_closing = false;
        self._queue_task = None;
        self.queue_seq = self.queue_seq.wrapping_add(1);
        cx.notify();
    }

    fn close_queue(&mut self, cx: &mut Context<Self>) {
        if !self.queue_open {
            return;
        }
        if let Some(queue) = &self.queue {
            queue.update(cx, |queue, _| queue.set_visible(false));
        }
        self.queue_open = false;
        self.queue_closing = true;
        self.queue_seq = self.queue_seq.wrapping_add(1);
        self._queue_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(QUEUE_SLIDE).await;
            let _ = this.update(cx, |this, cx| {
                this.queue_closing = false;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn toggle_on_top(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let on = !self.on_top;
        if let Err(err) = window_level::set_always_on_top(&*window, on) {
            log::warn!("mini player: keep on top failed: {err}");
            return;
        }
        self.on_top = on;
        if let Err(err) = cx.global_mut::<SettingsStore>().set_mini_player_on_top(on) {
            notify_save_error(cx, err);
        }
        cx.notify();
    }

    fn on_seek_forward(&mut self, _: &SeekForward, _: &mut Window, cx: &mut Context<Self>) {
        self.progress.update(cx, |p, cx| p.seek_step(1, cx));
    }

    fn on_seek_backward(&mut self, _: &SeekBackward, _: &mut Window, cx: &mut Context<Self>) {
        self.progress.update(cx, |p, cx| p.seek_step(-1, cx));
    }

    fn on_next_track(&mut self, _: &NextTrack, _: &mut Window, cx: &mut Context<Self>) {
        crate::services::play_next(cx);
    }

    fn on_previous_track(&mut self, _: &PreviousTrack, _: &mut Window, cx: &mut Context<Self>) {
        crate::services::play_previous(cx);
    }

    fn on_volume_up(&mut self, _: &VolumeUp, _: &mut Window, cx: &mut Context<Self>) {
        self.volume.update(cx, |v, cx| v.nudge(VOLUME_STEP, cx));
    }

    fn on_volume_down(&mut self, _: &VolumeDown, _: &mut Window, cx: &mut Context<Self>) {
        self.volume.update(cx, |v, cx| v.nudge(-VOLUME_STEP, cx));
    }

    fn on_play_pause(&mut self, _: &PlayPause, _: &mut Window, cx: &mut Context<Self>) {
        crate::services::toggle_play_pause(cx);
    }

    fn transport(&self) -> Div {
        h_flex()
            .flex_shrink_0()
            .gap_2()
            .items_center()
            .child(self.prev_button.clone())
            .child(self.play_button.clone())
            .child(self.next_button.clone())
    }

    fn like_button(&self, cx: &Context<Self>) -> Option<Div> {
        if !cx.global::<SettingsStore>().liked_enabled() {
            return None;
        }
        let track = self.track.as_ref()?;
        let (id, liked) = (track.id, track.liked);
        let (icon, color) = if liked {
            ("icons/s1-heart-fill.svg", Colors::primary(cx))
        } else {
            ("icons/s1-heart.svg", Colors::foreground(cx))
        };
        Some(
            div().flex_shrink_0().child(
                control_button("mini_like", icon, color, cx)
                    .tooltip(move |window, cx| {
                        let text = if liked {
                            tr().remove_from_liked.clone()
                        } else {
                            tr().add_to_liked.clone()
                        };
                        Tooltip::new(text).build(window, cx)
                    })
                    .on_click(move |_, _, cx| {
                        cx.global::<Services>().library.set_liked(id, !liked);
                    }),
            ),
        )
    }

    fn lyrics_toggle(&self, cx: &mut Context<Self>) -> Div {
        guard(
            div().flex_shrink_0().child(
                control_button(
                    "mini_lyrics",
                    "icons/s2-lyrics.svg",
                    toggle_color(self.lyrics_on, cx),
                    cx,
                )
                .tooltip(|window, cx| Tooltip::new(tr().lyrics.clone()).build(window, cx))
                .on_click(cx.listener(Self::toggle_lyrics)),
            ),
        )
    }

    fn queue_toggle(&self, cx: &mut Context<Self>) -> Div {
        guard(
            div().flex_shrink_0().child(
                control_button(
                    "mini_queue",
                    "icons/s2-queue.svg",
                    toggle_color(self.queue_open, cx),
                    cx,
                )
                .tooltip(|window, cx| Tooltip::new(tr().queue.clone()).build(window, cx))
                .on_click(cx.listener(Self::toggle_queue)),
            ),
        )
    }

    fn volume_slot(&self) -> Div {
        guard(
            div()
                .relative()
                .flex_shrink_0()
                .size(px(cover_volume::ICON_SIZE))
                .child(self.cover_volume.clone()),
        )
    }

    fn text_block(
        &self,
        lyric: Option<SharedString>,
        strip_metrics: Option<StripLyricsMetrics>,
        cx: &Context<Self>,
    ) -> Div {
        let (title, artists) = self
            .track
            .as_ref()
            .map(|t| (t.title.clone(), t.artists.clone()))
            .unwrap_or_default();
        let inline_headline = lyric.is_some() && strip_metrics.is_some_and(|m| m.inline_headline);
        let muted_fg = Colors::muted_foreground(cx);

        let block = if inline_headline {
            v_flex().w_full().min_w(px(0.)).gap(px(2.)).child(
                h_flex()
                    .w_full()
                    .min_w(px(0.))
                    .gap_1()
                    .items_baseline()
                    .child(
                        div()
                            .min_w(px(0.))
                            .truncate()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .when(!artists.is_empty(), |row| {
                        row.child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(muted_fg)
                                .child("·"),
                        )
                        .child(
                            div()
                                .flex_shrink(1.)
                                .min_w(px(0.))
                                .truncate()
                                .text_xs()
                                .text_color(muted_fg)
                                .child(artists),
                        )
                    }),
            )
        } else {
            v_flex()
                .w_full()
                .min_w(px(0.))
                .child(
                    div()
                        .max_w_full()
                        .truncate()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(
                    div()
                        .max_w_full()
                        .truncate()
                        .text_xs()
                        .text_color(muted_fg)
                        .child(artists),
                )
        };

        let metrics = strip_metrics.unwrap_or_else(|| StripLyricsMetrics::compute(136.));
        block.children(lyric.map(|line| {
            let max_h = metrics.line_h_px * metrics.max_lines as f32;
            div()
                .max_w_full()
                .pt(px(2.))
                .text_size(px(metrics.font_px))
                .font_weight(FontWeight::BOLD)
                .line_height(px(metrics.line_h_px))
                .max_h(px(max_h))
                .overflow_hidden()
                .when(metrics.max_lines == 1, |d| d.truncate())
                .text_color(Colors::primary(cx))
                .child(line)
        }))
    }

    fn chrome(&self, cx: &mut Context<Self>) -> Div {
        let cyber_chrome = cyber::chrome(cx);
        let pin_color = if self.on_top {
            cyber_chrome.map_or_else(|| Colors::primary(cx), |c| c.signal)
        } else {
            Colors::foreground(cx)
        };
        guard(
            h_flex()
                .absolute()
                .top(px(6.))
                .right(px(6.))
                .gap_1()
                .p(px(2.))
                .when(cyber_chrome.is_none(), |d| d.rounded_full())
                .when_some(cyber_chrome, |d, c| d.border_1().border_color(c.border))
                .bg(Colors::background(cx).opacity(if cyber_chrome.is_some() {
                    0.94
                } else {
                    SCRIM
                }))
                .when(self.can_pin, |d| {
                    d.child(
                        chrome_button("mini_pin", "icons/s1-pin.svg", pin_color, cx)
                            .tooltip(|window, cx| {
                                Tooltip::new(tr().keep_on_top.clone()).build(window, cx)
                            })
                            .on_click(cx.listener(Self::toggle_on_top)),
                    )
                })
                .child(
                    chrome_button(
                        "mini_full",
                        "icons/s1-expand.svg",
                        Colors::foreground(cx),
                        cx,
                    )
                    .tooltip(|window, cx| Tooltip::new(tr().full_player.clone()).build(window, cx))
                    .on_click(|_, _, cx| super::leave(cx)),
                )
                .when(close_keeps_app(cx), |d| {
                    d.child(
                        chrome_button("mini_close", "icons/s1-x.svg", Colors::foreground(cx), cx)
                            .tooltip(|window, cx| {
                                Tooltip::new(tr().close_window.clone()).build(window, cx)
                            })
                            .on_click(|_, window, _| window.remove_window()),
                    )
                }),
        )
    }

    fn strip_body(&self, w: f32, h: f32, cx: &mut Context<Self>) -> AnyElement {
        let strip_metrics = StripLyricsMetrics::compute(h);
        let lyric = self
            .lyrics_on
            .then(|| self.lyrics.read(cx).line())
            .flatten();
        let like = self.like_button(cx);
        let toggles_w = (CONTROL_SIZE + ROW_GAP) * 2. + ROW_GAP;
        let controls_w = TRANSPORT_W
            + like.as_ref().map_or(0., |_| CONTROL_SIZE + ROW_GAP)
            + cover_volume::ICON_SIZE
            + ROW_GAP
            + toggles_w;
        let cyber_chrome = cyber::chrome(cx);
        let side = (h - PAD * 2.).min(w - PAD * 2. - GAP - controls_w).max(0.);
        let thumb_radius = if cyber_chrome.is_some() {
            0.
        } else {
            STRIP_RADIUS
        };
        h_flex()
            .size_full()
            .p(px(PAD))
            .gap(px(GAP))
            .items_center()
            .child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .child(cover_layer(
                        self.thumb.clone(),
                        None,
                        side,
                        side,
                        thumb_radius,
                        Colors::secondary(cx),
                        Colors::muted_foreground(cx),
                    ))
                    .when_some(cyber_chrome, |d, c| {
                        d.child(
                            canvas(
                                |_, _, _| {},
                                move |bounds, (), window, _| {
                                    cyber::paint_inset_border(bounds, c.border, window);
                                    cyber::paint_mini_brackets(
                                        bounds, 7., 1.5, c.primary, c.signal, window,
                                    );
                                },
                            )
                            .absolute()
                            .inset_0(),
                        )
                    }),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .justify_between()
                    .child(self.text_block(lyric, Some(strip_metrics), cx))
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(ROW_GAP))
                                    .child(guard(self.transport()))
                                    .children(like.map(guard))
                                    .child(self.volume_slot())
                                    .child(div().flex_1())
                                    .child(self.lyrics_toggle(cx))
                                    .child(self.queue_toggle(cx)),
                            )
                            .child(guard(div().w_full().child(self.progress.read(cx).slider()))),
                    ),
            )
            .into_any_element()
    }

    fn cover_body(&self, w: f32, h: f32, overlay: bool, cx: &mut Context<Self>) -> AnyElement {
        let side = w.min(h);
        let cyber_chrome = cyber::chrome(cx);
        let scrim =
            Colors::background(cx).opacity(if cyber_chrome.is_some() { 0.92 } else { SCRIM });
        let metrics = CoverLyricsMetrics::compute(w, h, overlay);
        let around = self
            .lyrics_on
            .then(|| self.lyrics.read(cx).around())
            .flatten()
            .map(|around| {
                if !metrics.show_surrounding {
                    Around {
                        previous: None,
                        next: None,
                        ..around
                    }
                } else {
                    around
                }
            });
        let like = self.like_button(cx);
        let panel = overlay.then(|| {
            v_flex()
                .w_full()
                .gap_1()
                .px(px(PAD))
                .pt(px(PAD))
                .bg(scrim)
                .when_some(cyber_chrome, |d, c| d.border_t_1().border_color(c.border))
                .child(self.text_block(None, None, cx))
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .child(
                            h_flex()
                                .w(px(SIDE_GROUP_W))
                                .gap_1()
                                .children(like.map(guard)),
                        )
                        .child(guard(self.transport()))
                        .child(
                            h_flex()
                                .w(px(SIDE_GROUP_W))
                                .gap_1()
                                .justify_end()
                                .child(self.lyrics_toggle(cx))
                                .child(self.queue_toggle(cx))
                                .child(self.volume_slot()),
                        ),
                )
        });
        div()
            .size_full()
            .relative()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(cover_layer(
                        self.thumb.clone(),
                        self.full.clone(),
                        side,
                        side,
                        0.,
                        Colors::secondary(cx),
                        Colors::muted_foreground(cx),
                    )),
            )
            .child(
                v_flex()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .items_center()
                    .children(around.map(|around| lyric_block(around, w, metrics, cx)))
                    .children(panel)
                    .child(guard(
                        div()
                            .w_full()
                            .px(px(PAD))
                            .py(px(4.))
                            .bg(scrim)
                            .child(self.progress.read(cx).slider()),
                    )),
            )
            .into_any_element()
    }

    fn queue_layer(&self, h: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let queue = self.queue.clone()?;
        if !self.queue_open && !self.queue_closing {
            return None;
        }
        let closing = self.queue_closing;
        let shift = h * 0.12;
        Some(
            div()
                .absolute()
                .left_0()
                .top_0()
                .w_full()
                .h(px(h))
                .occlude()
                .bg(Colors::background(cx))
                .child(queue)
                .with_animation(
                    ("mini-queue", self.queue_seq),
                    Animation::new(QUEUE_SLIDE).with_easing(ease_out_quint()),
                    move |layer, delta| {
                        let t = if closing { 1. - delta } else { delta };
                        layer.top(px(shift * (1. - t))).opacity(t)
                    },
                )
                .into_any_element(),
        )
    }
}

impl Render for MiniPlayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let insets = gpui_component::window_paddings(window);
        let w = f32::from(viewport.width - insets.left - insets.right);
        let h = f32::from(viewport.height - insets.top - insets.bottom);
        let cover_layout = h >= COVER_LAYOUT_MIN_H;
        self.want_full(cover_layout, cx);
        let pointer_in = cfg!(target_os = "macos") || window.is_window_hovered();
        self.track_hover(self.pointer_over && pointer_in, cx);
        let seeking = self.progress.read(cx).slider().read(cx).is_interacting();
        let hovered = self.hovered || seeking;
        let overlay = hovered || self.cover_volume.read(cx).is_expanded();
        let queue_shown = self.queue_open || self.queue_closing;
        let body = if cover_layout {
            self.cover_body(w, h, overlay, cx)
        } else {
            self.strip_body(w, h, cx)
        };
        let queue_layer = self.queue_layer(h, cx);
        let cyber_chrome = cyber::chrome(cx);
        div()
            .id("mini_player")
            .key_context(MINI_CONTEXT)
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(Colors::background(cx))
            .on_action(cx.listener(Self::on_seek_forward))
            .on_action(cx.listener(Self::on_seek_backward))
            .on_action(cx.listener(Self::on_next_track))
            .on_action(cx.listener(Self::on_previous_track))
            .on_action(cx.listener(Self::on_volume_up))
            .on_action(cx.listener(Self::on_volume_down))
            .on_action(cx.listener(Self::on_play_pause))
            .window_control_area(WindowControlArea::Drag)
            .when(!cfg!(target_os = "windows"), |d| {
                d.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| this.should_move = true),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| this.should_move = false),
                )
                .on_mouse_move(cx.listener(|this, _, window, _| {
                    if std::mem::take(&mut this.should_move) {
                        window.start_window_move();
                    }
                }))
            })
            .child(div().absolute().size_0().track_focus(&self.focus_handle))
            .child(body)
            .when_some(cyber_chrome, |d, c| {
                d.child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, (), window, _| {
                            cyber::paint_inset_border(bounds, c.border, window);
                            cyber::paint_top_signal_rail(
                                bounds, c.primary, c.signal, c.rail, window,
                            );
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
            })
            .when(hovered && !queue_shown, |d| d.child(self.chrome(cx)))
            .children(queue_layer)
            .child(self.playlist_popup.clone())
            .child(
                div()
                    .id("mini_hover")
                    .absolute()
                    .inset_0()
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        if !*hovered {
                            this.set_pointer_over(false, cx);
                        }
                    }))
                    .on_mouse_move(cx.listener(|this, _: &MouseMoveEvent, _, cx| {
                        if !cx.has_active_drag() {
                            this.set_pointer_over(true, cx);
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.set_pointer_over(true, cx)),
                    ),
            )
    }
}

#[cfg(target_os = "macos")]
fn close_keeps_app(_: &App) -> bool {
    true
}

#[cfg(not(target_os = "macos"))]
fn close_keeps_app(cx: &App) -> bool {
    crate::tray_bridge::keeps_app(cx)
}

fn guard(el: Div) -> Div {
    el.occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

fn toggle_color(active: bool, cx: &App) -> gpui::Hsla {
    if active {
        Colors::primary(cx)
    } else {
        Colors::muted_foreground(cx)
    }
}

fn control_button(
    id: &'static str,
    icon: &'static str,
    color: gpui::Hsla,
    cx: &App,
) -> Stateful<Div> {
    let is_cyber = cyber::is_active(cx);
    let hover_bg = Colors::muted(cx);
    div()
        .id(id)
        .size(px(CONTROL_SIZE))
        .flex()
        .items_center()
        .justify_center()
        .when(!is_cyber, |d| d.rounded_full())
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .child(svg().path(icon).size(px(CONTROL_ICON)).text_color(color))
}

fn chrome_button(
    id: &'static str,
    icon: &'static str,
    color: gpui::Hsla,
    cx: &App,
) -> Stateful<Div> {
    let is_cyber = cyber::is_active(cx);
    let hover_bg = Colors::muted(cx);
    div()
        .id(id)
        .size(px(CHROME_SIZE))
        .flex()
        .items_center()
        .justify_center()
        .when(!is_cyber, |d| d.rounded_full())
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .child(svg().path(icon).size(px(CHROME_ICON)).text_color(color))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct StripLyricsMetrics {
    pub font_px: f32,
    pub line_h_px: f32,
    pub max_lines: usize,
    pub inline_headline: bool,
}

impl StripLyricsMetrics {
    pub(crate) fn compute(h: f32) -> Self {
        let font_px = (h * 0.14).clamp(17., 22.).round();
        let line_h_px = (font_px * 1.2).round();
        Self {
            font_px,
            line_h_px,
            max_lines: if h >= 172. { 2 } else { 1 },
            inline_headline: h < 142.,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CoverLyricsMetrics {
    pub active_font_px: f32,
    pub active_line_h_px: f32,
    pub active_max_lines: usize,
    pub side_font_px: f32,
    pub side_line_h_px: f32,
    pub side_max_lines: usize,
    pub show_surrounding: bool,
    pub shift_px: f32,
}

impl CoverLyricsMetrics {
    pub(crate) fn compute(w: f32, h: f32, overlay: bool) -> Self {
        let active_font_px = (w.min(h) * 0.084).clamp(22., 32.).round();
        let active_line_h_px = (active_font_px * 1.24).round();
        let side_font_px = (active_font_px * 0.68).clamp(15., 21.).round();
        let side_line_h_px = (side_font_px * 1.26).round();
        let available_h = if overlay { h - 148. } else { h - 40. };
        let show_surrounding = available_h >= active_line_h_px * 2.0 + side_line_h_px * 2.2 + 28.;
        let active_max_lines = if available_h >= active_line_h_px * 2.0 + 16. {
            2
        } else {
            1
        };
        let side_max_lines = if available_h >= active_line_h_px * 2.0 + side_line_h_px * 4.0 + 32. {
            2
        } else {
            1
        };
        Self {
            active_font_px,
            active_line_h_px,
            active_max_lines,
            side_font_px,
            side_line_h_px,
            side_max_lines,
            show_surrounding,
            shift_px: (active_line_h_px * 0.85).round(),
        }
    }
}

fn lyric_block(around: Around, width: f32, metrics: CoverLyricsMetrics, cx: &App) -> AnyElement {
    let muted = Colors::muted_foreground(cx);
    let accent = Colors::primary(cx);
    let cyber_chrome = cyber::chrome(cx);
    let side_max_h = metrics.side_line_h_px * metrics.side_max_lines as f32;
    let active_max_h = metrics.active_line_h_px * metrics.active_max_lines as f32;
    let side_line = |text: Option<SharedString>| {
        div()
            .w_full()
            .text_size(px(metrics.side_font_px))
            .font_weight(FontWeight::MEDIUM)
            .line_height(px(metrics.side_line_h_px))
            .max_h(px(side_max_h))
            .overflow_hidden()
            .text_color(muted)
            .children(text)
    };
    let shift = metrics.shift_px;
    let box_w = (width - PAD * 2.).max(0.);
    div()
        .relative()
        .w(px(box_w))
        .mx(px(PAD))
        .mb(px(8.))
        .px(px(14.))
        .py(px(8.))
        .when(cyber_chrome.is_none(), |d| d.rounded(px(10.)))
        .when_some(cyber_chrome, |d, c| {
            d.border_1().border_color(c.border).child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .w(px(3.))
                    .bg(c.primary),
            )
        })
        .overflow_hidden()
        .bg(Colors::background(cx).opacity(if cyber_chrome.is_some() { 0.94 } else { 0.88 }))
        .child(
            v_flex()
                .relative()
                .w_full()
                .gap(px(5.))
                .text_center()
                .when(metrics.show_surrounding, |col| {
                    col.child(side_line(around.previous))
                })
                .child(
                    div()
                        .w_full()
                        .text_size(px(metrics.active_font_px))
                        .font_weight(FontWeight::BOLD)
                        .line_height(px(metrics.active_line_h_px))
                        .max_h(px(active_max_h))
                        .overflow_hidden()
                        .text_color(accent)
                        .children(around.current),
                )
                .when(metrics.show_surrounding, |col| {
                    col.child(side_line(around.next))
                })
                .with_animation(
                    ("mini-lyrics", around.key),
                    Animation::new(LYRIC_SLIDE).with_easing(ease_out_quint()),
                    move |block, delta| {
                        block
                            .top(px(shift * (1. - delta)))
                            .opacity(0.35 + 0.65 * delta)
                    },
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_lyrics_metrics_are_large_and_adapt_to_overlay_room() {
        // Large mini player without hover overlay: big bold active line + surrounding lines.
        let large = CoverLyricsMetrics::compute(420., 420., false);
        assert!(large.active_font_px >= 28.);
        assert!(large.side_font_px >= 18.);
        assert!(large.active_font_px > large.side_font_px);
        assert!(large.show_surrounding);
        assert_eq!(large.active_max_lines, 2);

        // Compact cover layout with hover overlay open hides surrounding lines to prevent clipping.
        let compact_hover = CoverLyricsMetrics::compute(360., 220., true);
        assert!(compact_hover.active_font_px >= 22.);
        assert!(!compact_hover.show_surrounding);

        // Same compact cover height when unhovered has plenty of room for surrounding lines.
        let compact_idle = CoverLyricsMetrics::compute(360., 220., false);
        assert!(compact_idle.show_surrounding);
    }

    #[test]
    fn strip_lyrics_metrics_scale_cleanly_without_clipping() {
        let compact = StripLyricsMetrics::compute(120.);
        assert!(compact.font_px >= 17.);
        assert!(compact.inline_headline);
        assert_eq!(compact.max_lines, 1);

        let default_strip = StripLyricsMetrics::compute(136.);
        assert!(default_strip.font_px >= 18.);
        assert!(default_strip.inline_headline);

        let tall_strip = StripLyricsMetrics::compute(180.);
        assert!(tall_strip.font_px >= 20.);
        assert!(!tall_strip.inline_headline);
        assert_eq!(tall_strip.max_lines, 2);
    }
}
