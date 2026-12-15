use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use audio_engine::EngineEvent;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, ClickEvent, Context, Div, ElementId, FontWeight, Hsla, Image,
    InteractiveElement, IntoElement, ObjectFit, ParentElement, Pixels, Render, SharedString, Size,
    StatefulInteractiveElement, Styled, StyledImage, Subscription, Window, div, img, point, px,
    rems,
};
use gpui_component::{
    VirtualListScrollHandle, h_flex,
    scroll::{ScrollableElement, ScrollbarAxis},
    v_flex, v_virtual_list,
};

use crate::cover_art_cache::CoverArtCache;
use crate::theme_colors::Colors;
use crate::track_list::{
    LIKE_ROW_GROUP, MenuPlace, RowButtonColors, TrackMenu, TrackRowBase, add_to_playlist_button,
    like_button, track_context_menu, track_duration, view_action,
};
use ui_components::cover_placeholder::cover_placeholder;

use crate::library_service::LibraryEvent;
use crate::library_views::track_row::build_artist_map;
use crate::localization::tr;
use crate::panel_header::{
    HEADER_HEIGHT, panel_header, panel_header_actions, panel_header_button,
    panel_header_button_colored,
};
use crate::playback_queue::{QueueSource, RemoveOutcome};
use crate::playlist_popup::OpenAddToPlaylist;
use crate::services::Services;
use crate::settings_store::SettingsStore;
use crate::similar_tracks::{self, OnApplied};
use ui_resources::i18n::track_menu_strings;

const MINI_ARTIST_ROWS: f32 = 5.;

#[derive(Clone)]
struct DraggedQueueTrack {
    from_ix: usize,
    title: SharedString,
}

impl Render for DraggedQueueTrack {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_1()
            .rounded_md()
            .bg(Colors::popover(cx))
            .text_color(Colors::popover_foreground(cx))
            .border_1()
            .border_color(Colors::border(cx))
            .text_sm()
            .opacity(0.9)
            .child(self.title.clone())
    }
}

#[derive(Clone, Copy)]
struct QueueRowParams {
    muted: Hsla,
    muted_fg: Hsla,
    border: Hsla,
    accent: Hsla,
    list_hover: Hsla,
    liked_enabled: bool,
    playlists_enabled: bool,
    show_track_duration: bool,
    show_queue_actions: bool,
    show_queue_artist: bool,
    item_height: f32,
    section_height: f32,
    cover_size: f32,
    buttons: RowButtonColors,
}

impl QueueRowParams {
    fn from_cx(list_room: Option<f32>, cx: &mut Context<QueueView>) -> Self {
        let settings = cx.global::<SettingsStore>();
        let rem = f32::from(settings.font_scale().px());
        let artist_row_h = rem * 3.0 + 1.;
        let show_queue_artist = settings.show_queue_artist()
            && list_room.is_none_or(|room| room >= artist_row_h * MINI_ARTIST_ROWS);
        Self {
            muted: Colors::muted(cx),
            muted_fg: Colors::muted_foreground(cx),
            border: Colors::border(cx),
            accent: Colors::accent(cx),
            list_hover: Colors::list_hover(cx),
            liked_enabled: settings.liked_enabled(),
            playlists_enabled: settings.playlists_enabled(),
            show_track_duration: settings.show_track_duration(),
            show_queue_actions: settings.show_queue_actions(),
            show_queue_artist,
            item_height: if show_queue_artist {
                artist_row_h
            } else {
                rem * 2.25 + 1.
            },
            section_height: rem * 1.75 + 1.,
            cover_size: if show_queue_artist {
                rem * 2.0
            } else {
                rem * 1.5
            },
            buttons: RowButtonColors::from_cx(cx),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QueueListItem {
    Track(usize),
    NextInQueue,
    NextFromContext,
}

struct Track {
    base: TrackRowBase,
    artist: SharedString,
    cover: Option<Arc<Image>>,
}

impl Track {
    pub fn from_library_track(
        src: &music_library::Track,
        artist_by_track: &HashMap<i64, SharedString>,
        cover_art_cache: &mut CoverArtCache,
        library: &crate::library_service::LibraryService,
    ) -> Self {
        Self {
            base: TrackRowBase::from_track(src),
            artist: artist_by_track.get(&src.id).cloned().unwrap_or_default(),
            cover: cover_art_cache.get_small(src.cover_art_id, library),
        }
    }
}

pub struct QueueView {
    tracks: Vec<Track>,
    /// The queue's own tracks, index for index with `tracks`: what the track menu acts on.
    queue_tracks: Vec<Rc<music_library::Track>>,
    current_index: Option<usize>,
    user_queued: usize,
    next_up_label: SharedString,
    list_items: Vec<QueueListItem>,
    cached_heights: (f32, f32),
    is_playing: bool,
    visible: bool,
    item_sizes: Rc<Vec<Size<Pixels>>>,
    scroll_handle: VirtualListScrollHandle,
    on_similar_applied: OnApplied,
    mini_close: Option<OnApplied>,
    current_away: bool,
    _subscription: Subscription,
    _status_subscription: Subscription,
    _library_subscription: Subscription,
    _settings_subscription: Subscription,
    _app_events: crate::view_cache::AppEvents,
}

impl QueueView {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let services = cx.global::<Services>();
        let engine_event_bus = services.engine_event_bus.clone();
        let library_event_bus = services.library_event_bus.clone();
        let is_playing = services
            .is_playing
            .load(std::sync::atomic::Ordering::Relaxed);

        let subscription =
            cx.subscribe(
                &engine_event_bus,
                |this, _, event: &EngineEvent, cx| match event {
                    EngineEvent::Playing if !this.is_playing => {
                        this.is_playing = true;
                        cx.notify();
                    }
                    EngineEvent::Paused if this.is_playing => {
                        this.is_playing = false;
                        cx.notify();
                    }
                    EngineEvent::TrackEnded if this.is_playing => {
                        this.is_playing = false;
                        cx.notify();
                    }
                    EngineEvent::Stopped => {
                        this.is_playing = false;
                        cx.notify();
                    }
                    _ => {}
                },
            );

        let playback_status = cx.global::<Services>().playback_status.clone();
        let status_subscription = cx.subscribe(
            &playback_status,
            |this, status, event: &crate::playback_status::StatusChanged, cx| {
                let loading = status.read(cx).phase() != crate::playback_status::Phase::Idle;
                if event.track_changed || loading {
                    this.refresh_tracks(cx);
                    if this.visible {
                        this.scroll_current_into_view();
                    }
                    cx.notify();
                }
            },
        );

        let library_subscription =
            cx.subscribe(&library_event_bus, |this, _, event: &LibraryEvent, cx| {
                match event {
                    LibraryEvent::TrackLikedChanged { .. } | LibraryEvent::LikesImported { .. } => {
                        let Some((ids, liked)) = event.liked_update() else {
                            return;
                        };
                        let mut changed = false;
                        for t in this.tracks.iter_mut() {
                            if ids.contains(&t.base.id) && t.base.liked != liked {
                                t.base.liked = liked;
                                changed = true;
                            }
                        }
                        if changed {
                            cx.notify();
                        }
                    }
                    LibraryEvent::PlaylistTracksChanged { .. } | LibraryEvent::PlaylistsChanged => {
                        // Services has already synced the queue if it was
                        // backed by this playlist; refresh our snapshot.
                        this.refresh_tracks(cx);
                    }
                    LibraryEvent::QueueChanged => {
                        let len_before = this.tracks.len();
                        this.refresh_tracks(cx);
                        if this.visible && this.tracks.len() > len_before {
                            if this.user_queued > 0 {
                                this.scroll_current_into_view();
                            } else if !this.list_items.is_empty() {
                                this.scroll_handle.scroll_to_item(
                                    this.list_items.len() - 1,
                                    gpui::ScrollStrategy::Top,
                                );
                            }
                        }
                    }
                    LibraryEvent::CatalogChanged => {
                        this.rebuild_tracks(cx);
                    }
                    _ => {}
                }
            });

        let settings_subscription = cx.observe_global::<SettingsStore>(|_, cx| cx.notify());

        let mut result = Self {
            tracks: Vec::new(),
            queue_tracks: Vec::new(),
            current_index: None,
            user_queued: 0,
            next_up_label: track_menu_strings().next_up.clone(),
            list_items: Vec::new(),
            cached_heights: (0., 0.),
            is_playing,
            visible: false,
            scroll_handle: VirtualListScrollHandle::new(),
            on_similar_applied: {
                let view = cx.weak_entity();
                Rc::new(move |cx: &mut gpui::App| {
                    let _ = view.update(cx, |this, cx| {
                        this.refresh_tracks(cx);
                        this.scroll_current_into_view();
                    });
                })
            },
            mini_close: None,
            current_away: false,
            _subscription: subscription,
            _status_subscription: status_subscription,
            _library_subscription: library_subscription,
            _settings_subscription: settings_subscription,
            _app_events: crate::view_cache::follow_app_events(cx),
            item_sizes: Rc::new(Vec::new()),
        };
        similar_tracks::set_queue_refresh(result.on_similar_applied.clone(), cx);
        result.refresh_tracks(cx);
        result
    }

    pub fn for_mini_player(mut self, on_close: OnApplied) -> Self {
        self.mini_close = Some(on_close);
        self
    }

    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
        if visible {
            self.current_away = false;
            self.scroll_current_into_view();
        }
    }

    fn scroll_current_into_view(&self) {
        if let Some(ix) = self.current_index {
            self.scroll_handle
                .scroll_to_item(ix, gpui::ScrollStrategy::Top);
        }
    }

    fn note_current_away(
        &mut self,
        room: f32,
        item_height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let offset = f32::from(self.scroll_handle.offset().y);
        let last_top = (room - item_height).max(0.);
        let away = self.current_index.is_some_and(|ix| {
            let top = ix as f32 * item_height + offset;
            top < -0.5 || top > last_top + 0.5
        });
        if away != self.current_away {
            self.current_away = away;
            let view = cx.entity();
            window.on_next_frame(move |_, cx| view.update(cx, |_, cx| cx.notify()));
        }
    }

    /// The row's "x": takes the track at `track_ix` out of the queue. The track menu's Remove
    /// from queue calls it too.
    fn remove_at(&mut self, track_ix: usize, cx: &mut Context<Self>) {
        let services = cx.global::<Services>();
        let outcome = services
            .playback_queue
            .borrow_mut()
            .remove_track_at(track_ix);
        match outcome {
            RemoveOutcome::PlayNext(next) => {
                if self.is_playing {
                    services.play_track(&next);
                } else {
                    services.load_track(&next);
                }
            }
            RemoveOutcome::Stopped => {
                services
                    .current_position_ms
                    .store(0, std::sync::atomic::Ordering::Relaxed);
                services.stop_playback();
            }
            RemoveOutcome::Unaffected => {}
        }
        self.refresh_tracks(cx);
        crate::services::queue_mutated(cx);
    }

    /// The row's click: plays the queue from `track_ix`. The track menu's Play calls it too.
    fn play_at(track_ix: usize, cx: &mut App) {
        let services = cx.global::<Services>();
        let mut queue = services.playback_queue.borrow_mut();
        let track = queue.play_track_at(track_ix).cloned();
        drop(queue);
        if let Some(track) = track {
            services.play_track(&track);
            crate::services::save_playback(cx);
        }
    }

    pub fn refresh_tracks(&mut self, cx: &mut Context<Self>) {
        self.load_tracks(false, cx);
    }

    fn rebuild_tracks(&mut self, cx: &mut Context<Self>) {
        self.load_tracks(true, cx);
    }

    fn load_tracks(&mut self, force: bool, cx: &mut Context<Self>) {
        let services = cx.global::<Services>();
        let queue = services.playback_queue.borrow();
        let new_tracks = queue.tracks_vec();
        let new_index = queue.current_index();
        let new_user_queued = queue.user_queued_count();
        let source = queue.source();
        drop(queue);
        let is_same_queue = self.tracks.len() == new_tracks.len()
            && self
                .tracks
                .iter()
                .zip(new_tracks.iter())
                .all(|(x, y)| x.base.id == y.id);

        if force || !is_same_queue {
            let artist_by_track = build_artist_map(&services.library, &new_tracks);
            let mut art_cache = services.cover_art_cache.borrow_mut();

            self.tracks = new_tracks
                .iter()
                .map(|x| {
                    Track::from_library_track(
                        x,
                        &artist_by_track,
                        &mut art_cache,
                        &services.library,
                    )
                })
                .collect();
        };
        let next_up_label = if new_user_queued > 0 {
            match source {
                QueueSource::Playlist(id) => services
                    .library
                    .playlists()
                    .iter()
                    .find(|p| p.id == id)
                    .map(|p| {
                        SharedString::from(format!(
                            "{}: {}",
                            track_menu_strings().next_from,
                            p.name
                        ))
                    })
                    .unwrap_or_else(|| track_menu_strings().next_up.clone()),
                QueueSource::AllTracks => SharedString::from(format!(
                    "{}: {}",
                    track_menu_strings().next_from,
                    tr().all_tracks
                )),
                QueueSource::Unknown => track_menu_strings().next_up.clone(),
            }
        } else {
            track_menu_strings().next_up.clone()
        };
        let new_list_items = build_list_items(self.tracks.len(), new_index, new_user_queued);
        if new_list_items != self.list_items {
            self.list_items = new_list_items;
            self.item_sizes = Rc::new(Vec::new());
        }
        self.queue_tracks = new_tracks;
        self.current_index = new_index;
        self.user_queued = new_user_queued;
        self.next_up_label = next_up_label;
        cx.notify();
    }

    fn virtual_list_item_sizes(
        &mut self,
        item_height: f32,
        section_height: f32,
    ) -> Rc<Vec<Size<Pixels>>> {
        if self.list_items.len() == self.item_sizes.len()
            && self.cached_heights == (item_height, section_height)
        {
            self.item_sizes.clone()
        } else {
            let sizes = self
                .list_items
                .iter()
                .map(|item| {
                    let h = match item {
                        QueueListItem::Track(_) => item_height,
                        QueueListItem::NextInQueue | QueueListItem::NextFromContext => {
                            section_height
                        }
                    };
                    Size::new(px(0.), px(h))
                })
                .collect();
            self.item_sizes = Rc::new(sizes);
            self.cached_heights = (item_height, section_height);
            self.item_sizes.clone()
        }
    }
}

impl Render for QueueView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let header = queue_header(
            cx,
            !self.tracks.is_empty(),
            &self.on_similar_applied,
            self.mini_close.clone(),
            self.current_away,
        );

        if self.tracks.is_empty() {
            return queue_empty_state(cx, header);
        }

        let list_room = self.mini_close.is_some().then(|| {
            let frame = gpui_component::window_paddings(window);
            f32::from(window.viewport_size().height - frame.top - frame.bottom) - HEADER_HEIGHT
        });
        let params = QueueRowParams::from_cx(list_room, cx);

        v_flex().size_full().child(header).child(
            v_flex()
                .relative()
                .flex_1()
                .child(
                    v_virtual_list(
                        cx.entity().clone(),
                        "queue_list",
                        self.virtual_list_item_sizes(params.item_height, params.section_height),
                        move |view, visible_range, window, cx| {
                            if let Some(room) = list_room {
                                view.note_current_away(room, params.item_height, window, cx);
                            }
                            visible_range
                                .map(|list_ix| match view.list_items[list_ix] {
                                    QueueListItem::Track(track_ix) => {
                                        queue_visible_range_row(cx, view, &params, track_ix)
                                            .into_any_element()
                                    }
                                    QueueListItem::NextInQueue => queue_section_row(
                                        track_menu_strings().next_in_queue.clone(),
                                        &params,
                                    )
                                    .into_any_element(),
                                    QueueListItem::NextFromContext => {
                                        queue_section_row(view.next_up_label.clone(), &params)
                                            .into_any_element()
                                    }
                                })
                                .collect::<Vec<_>>()
                        },
                    )
                    .track_scroll(&self.scroll_handle)
                    .flex_1(),
                )
                .scrollbar(&self.scroll_handle, ScrollbarAxis::Vertical),
        )
    }
}

fn build_list_items(
    track_count: usize,
    current_index: Option<usize>,
    user_queued: usize,
) -> Vec<QueueListItem> {
    let Some(cur) = current_index.filter(|&c| c < track_count && user_queued > 0) else {
        return (0..track_count).map(QueueListItem::Track).collect();
    };
    let queued_end = (cur + 1 + user_queued).min(track_count);
    if queued_end <= cur + 1 {
        return (0..track_count).map(QueueListItem::Track).collect();
    }
    let has_after = queued_end < track_count;
    let mut items = Vec::with_capacity(track_count + 1 + usize::from(has_after));
    items.extend((0..=cur).map(QueueListItem::Track));
    items.push(QueueListItem::NextInQueue);
    items.extend((cur + 1..queued_end).map(QueueListItem::Track));
    if has_after {
        items.push(QueueListItem::NextFromContext);
        items.extend((queued_end..track_count).map(QueueListItem::Track));
    }
    items
}

fn queue_section_row(label: SharedString, params: &QueueRowParams) -> Div {
    h_flex()
        .w_full()
        .h(px(params.section_height))
        .pl_4()
        .pr_2()
        .items_center()
        .border_b(px(1.))
        .border_color(params.border)
        .child(
            div()
                .w_full()
                .overflow_hidden()
                .text_ellipsis()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(params.muted_fg)
                .child(label),
        )
}

fn queue_visible_range_row(
    cx: &mut Context<QueueView>,
    view: &mut QueueView,
    params: &QueueRowParams,
    track_ix: usize,
) -> AnyElement {
    let menu = view.queue_tracks.get(track_ix).map(|track| TrackMenu {
        track: track.clone(),
        liked: view.tracks[track_ix].base.liked,
        place: MenuPlace::Queue {
            navigable: view.mini_close.is_none(),
        },
        play: Rc::new(move |_, cx| QueueView::play_at(track_ix, cx)),
        remove_from_queue: Some(view_action(cx.weak_entity(), move |this, _, cx| {
            this.remove_at(track_ix, cx)
        })),
    });
    let row = queue_row(cx, view, params, track_ix);
    match menu {
        Some(menu) => track_context_menu(row, menu).into_any_element(),
        None => row.into_any_element(),
    }
}

fn queue_row(
    cx: &mut Context<QueueView>,
    view: &mut QueueView,
    params: &QueueRowParams,
    track_ix: usize,
) -> gpui::Stateful<Div> {
    let track = &view.tracks[track_ix];
    let track_id = track.base.id;
    let is_current = Some(track_ix) == view.current_index;
    let hover_preview = view
        .mini_close
        .is_none()
        .then(|| view.queue_tracks.get(track_ix).cloned())
        .flatten();
    let artist_for_hover = track.artist.clone();
    let list_id = cx.entity_id();

    let current_title_color = is_current
        .then(|| crate::track_list::current_title_color(cx))
        .flatten();

    h_flex()
        .id(ElementId::Integer(track_ix as u64))
        .group(LIKE_ROW_GROUP)
        .w_full()
        .h(px(params.item_height))
        .pl_4()
        .pr_2()
        .gap_1()
        .items_center()
        .border_b(px(1.))
        .border_color(params.border)
        .when(is_current, |s| crate::track_list::current_row(s, cx))
        .when(current_title_color.is_none(), |s| {
            s.hover(|s| s.bg(params.list_hover))
        })
        .child(album_cover_cell(params, track.cover.clone()))
        .when_else(
            params.show_queue_artist,
            |row| {
                row.child(
                    v_flex()
                        .ml_2()
                        .flex_1()
                        .min_w(px(0.))
                        .justify_center()
                        .child(
                            div()
                                .w_full()
                                .overflow_hidden()
                                .text_ellipsis()
                                .text_sm()
                                .when(is_current, |d| d.font_weight(FontWeight::SEMIBOLD))
                                .when_some(current_title_color, |d, color| d.text_color(color))
                                .child(track.base.title.clone()),
                        )
                        .child(
                            div()
                                .w_full()
                                .overflow_hidden()
                                .text_ellipsis()
                                .text_xs()
                                .text_color(params.muted_fg)
                                .child(track.artist.clone()),
                        ),
                )
            },
            |row| {
                row.child(
                    div()
                        .ml_2()
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_sm()
                        .when(is_current, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .when_some(current_title_color, |d, color| d.text_color(color))
                        .child(track.base.title.clone()),
                )
            },
        )
        .when(
            params.show_queue_actions && params.playlists_enabled,
            |row| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .id(ElementId::NamedInteger(
                            "queue-playlist".into(),
                            track_ix as u64,
                        ))
                        .child(add_to_playlist_button(track_id, &params.buttons)),
                )
            },
        )
        .when(params.show_queue_actions && params.liked_enabled, |row| {
            row.child(
                div()
                    .flex_shrink_0()
                    .id(ElementId::NamedInteger(
                        "queue-like".into(),
                        track_ix as u64,
                    ))
                    .child(like_button(track_id, track.base.liked, &params.buttons)),
            )
        })
        .when(params.show_track_duration, |row| {
            row.child(track_duration(cx, track.base.duration.clone()))
        })
        .child(
            div()
                .id(ElementId::NamedInteger(
                    "remove-from-queue".into(),
                    track_ix as u64,
                ))
                .flex_shrink_0()
                .size(rems(26. / 16.))
                .flex()
                .items_center()
                .justify_center()
                .when(!params.buttons.squared, |d| d.rounded_full())
                .cursor(gpui::CursorStyle::PointingHand)
                .opacity(0.)
                .group_hover(LIKE_ROW_GROUP, |s| s.opacity(1.))
                .hover(|s| s.bg(params.accent))
                .tooltip(|window, cx| {
                    gpui_component::tooltip::Tooltip::new(tr().remove_from_queue.clone())
                        .build(window, cx)
                })
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.remove_at(track_ix, cx);
                }))
                .child(
                    gpui::svg()
                        .path("icons/s1-x.svg")
                        .size(rems(14. / 16.))
                        .text_color(params.muted_fg),
                ),
        )
        .on_click(move |_, _, cx| QueueView::play_at(track_ix, cx))
        .when_some(hover_preview, |row, track_for_hover| {
            row.on_hover(move |hovered, _, cx| {
                crate::track_spectrum::on_row_hover(
                    *hovered,
                    list_id,
                    &track_for_hover,
                    artist_for_hover.clone(),
                    cx,
                );
            })
        })
        .on_drag(
            DraggedQueueTrack {
                from_ix: track_ix,
                title: track.base.title.clone(),
            },
            |drag, _, _, cx| {
                cx.stop_propagation();
                cx.new(|_| drag.clone())
            },
        )
        .drag_over::<DraggedQueueTrack>(move |style, drag, _, cx| {
            // The dragged item lands below the target when moving
            // down (the target shifts up after removal) and above
            // it when moving up; match the indicator to that gap.
            // When indicating the top gap, drop the row's own bottom
            // divider so only the single indicator line shows.
            let style = if drag.from_ix < track_ix {
                style.border_b_2()
            } else {
                style.border_t_2().border_b(px(0.))
            };
            style.border_color(Colors::drag_border(cx))
        })
        .on_drop(cx.listener(move |this, drag: &DraggedQueueTrack, _, cx| {
            if drag.from_ix == track_ix {
                return;
            }
            let services = cx.global::<Services>();
            services
                .playback_queue
                .borrow_mut()
                .move_track(drag.from_ix, track_ix);
            this.refresh_tracks(cx);
            crate::services::queue_mutated(cx);
        }))
}

fn queue_empty_state(cx: &Context<QueueView>, header: Div) -> Div {
    v_flex().size_full().child(header).child(
        div()
            .px_4()
            .pt_2()
            .text_sm()
            .text_color(Colors::muted_foreground(cx))
            .child(tr().queue_is_empty.clone()),
    )
}

fn queue_header(
    cx: &mut Context<QueueView>,
    has_tracks: bool,
    on_similar_applied: &OnApplied,
    mini_close: Option<OnApplied>,
    current_away: bool,
) -> Div {
    let settings = cx.global::<SettingsStore>();
    let playlists_enabled = settings.playlists_enabled();
    let full = mini_close.is_none();
    let scale = settings.font_scale().ui_scale();
    let actions = panel_header_actions()
        .when(has_tracks && current_away, |d| {
            d.child(
                panel_header_button(
                    "queue-show-current",
                    "icons/locate.svg",
                    tr().queue_show_current.clone(),
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.scroll_current_into_view();
                    cx.notify();
                })),
            )
        })
        .when(has_tracks && similar_tracks::is_running(cx), |d| {
            d.child(similar_tracks::queue_menu(
                on_similar_applied.clone(),
                scale,
                !full,
                cx,
            ))
        })
        .when(full && has_tracks && playlists_enabled, |d| {
            d.child(
                panel_header_button(
                    "save-queue-to-playlist",
                    "icons/s1-queue-save.svg",
                    tr().save_queue_to_playlist.clone(),
                    cx,
                )
                .on_click(cx.listener(|_, event: &ClickEvent, _, cx| {
                    let track_ids: Vec<i64> = {
                        let queue = cx.global::<Services>().playback_queue.borrow();
                        queue
                            .original_order_vec()
                            .unwrap_or_else(|| queue.tracks_vec())
                            .iter()
                            .map(|t| t.id)
                            .collect()
                    };
                    let click_pos = event.position();
                    let anchor = point(click_pos.x - px(260.), click_pos.y + px(8.));
                    let bus = cx.global::<Services>().playlist_popup_bus.clone();
                    bus.update(cx, |_, cx| {
                        cx.emit(OpenAddToPlaylist {
                            track_ids,
                            anchor,
                            create: false,
                        });
                    });
                })),
            )
        })
        .when(full && has_tracks, |d| {
            d.child(
                panel_header_button(
                    "clear-queue",
                    "icons/s1-trash.svg",
                    tr().clear_queue.clone(),
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    let services = cx.global::<Services>();
                    services.playback_queue.borrow_mut().clear();
                    services
                        .current_position_ms
                        .store(0, std::sync::atomic::Ordering::Relaxed);
                    services.stop_playback();
                    this.refresh_tracks(cx);
                    crate::services::queue_mutated(cx);
                })),
            )
        })
        .when_some(mini_close, |d, on_close| {
            d.child(
                panel_header_button_colored(
                    "close-queue",
                    "icons/s2-queue.svg",
                    tr().queue.clone(),
                    Colors::primary(cx),
                    cx,
                )
                .on_click(move |_, _, cx| on_close(cx)),
            )
        });
    panel_header(tr().queue.clone(), actions, cx)
}

fn album_cover_cell(params: &QueueRowParams, cover_img: Option<Arc<Image>>) -> AnyElement {
    let cover_size = params.cover_size;

    if let Some(cover_img) = cover_img {
        img(cover_img)
            .flex_shrink_0()
            .w(px(cover_size))
            .h(px(cover_size))
            .rounded(px(3.))
            .object_fit(ObjectFit::Cover)
            .with_fallback({
                let bg = params.muted;
                let fg = params.muted_fg;
                move || cover_placeholder(cover_size, 3., bg, fg).into_any_element()
            })
            .into_any_element()
    } else {
        cover_placeholder(cover_size, 3., params.muted, params.muted_fg).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{QueueListItem, build_list_items};

    #[test]
    fn list_items_without_user_queued_have_no_separators() {
        assert_eq!(
            build_list_items(3, Some(1), 0),
            vec![
                QueueListItem::Track(0),
                QueueListItem::Track(1),
                QueueListItem::Track(2),
            ]
        );
        assert_eq!(
            build_list_items(2, None, 1),
            vec![QueueListItem::Track(0), QueueListItem::Track(1)]
        );
    }

    #[test]
    fn list_items_insert_next_in_queue_and_next_from_context_around_block() {
        assert_eq!(
            build_list_items(5, Some(1), 2),
            vec![
                QueueListItem::Track(0),
                QueueListItem::Track(1),
                QueueListItem::NextInQueue,
                QueueListItem::Track(2),
                QueueListItem::Track(3),
                QueueListItem::NextFromContext,
                QueueListItem::Track(4),
            ]
        );
    }

    #[test]
    fn list_items_omit_next_from_context_when_block_reaches_end() {
        assert_eq!(
            build_list_items(4, Some(1), 2),
            vec![
                QueueListItem::Track(0),
                QueueListItem::Track(1),
                QueueListItem::NextInQueue,
                QueueListItem::Track(2),
                QueueListItem::Track(3),
            ]
        );
    }
}
