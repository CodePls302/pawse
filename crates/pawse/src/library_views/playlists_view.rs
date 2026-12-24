use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use audio_engine::EngineEvent;
use gpui::prelude::FluentBuilder;
use gpui::{
    AppContext, Context, ElementId, Entity, EventEmitter, FontWeight, Hsla, Image,
    InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, Render, SharedString,
    Size, StatefulInteractiveElement, Styled, Subscription, Window, canvas, div, px, size, svg,
};
use gpui_component::{
    Disableable, Icon, Selectable, Sizable, VirtualListScrollHandle,
    button::{Button, ButtonVariants},
    h_flex,
    input::{self, Input, InputEvent, InputState},
    scroll::{ScrollableElement, ScrollbarAxis},
    tooltip::Tooltip,
    v_flex, v_virtual_list,
};
use nucleo_matcher::{Config, Matcher};
use ui_components::cover_thumb::cover_mosaic;
use ui_components::tooltip::NativeTooltip;
use ui_resources::i18n::{playlist_features_strings, playlist_import_strings};

use crate::cover_art_cache::CoverArtCache;
use crate::library_service::{LibraryEvent, LibraryService};
use crate::library_views::playlist_appearance_dialog::open_playlist_appearance_dialog;
use crate::library_views::playlist_context_menu::{
    PlaylistMenu, group_header_context_menu, playlist_context_menu,
};
use crate::library_views::playlist_edit_dialog::{
    open_create_group_dialog, open_edit_playlist_dialog,
};
use crate::library_views::playlist_import::{self, PlaylistImport};
use crate::library_views::playlist_merge_dialog::open_merge_playlists_dialog;
use crate::localization::tr;
use crate::playback_queue::QueueSource;
use crate::playback_status::StatusChanged;
use crate::playlist_appearance::describe_overrides;
use crate::services::Services;
use crate::settings_store::SettingsStore;
use crate::spectrum_view::mini::{self, MiniSlot};
use crate::spectrum_view::playlist_waveform::{
    self, PlaylistWaveformState, WAVEFORM_HEIGHT, WAVEFORM_WIDTH, resolve_playlist_waveform_state,
};
use crate::theme_colors::Colors;
use crate::track_list::LIKE_ROW_GROUP;
use app_core::fuzzy::fuzzy_sorted;

#[derive(Clone, Debug)]
pub struct PlaylistSelectedEvent {
    pub playlist: music_library::PlaylistSummary,
}

#[derive(Clone, Debug)]
pub struct AllTracksSelectedEvent;

#[derive(Clone)]
struct DraggedPlaylist {
    playlist_id: i64,
    pinned: bool,
    visual_ix: usize,
    name: SharedString,
}

impl Render for DraggedPlaylist {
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
            .opacity(0.92)
            .child(self.name.clone())
    }
}

#[derive(Clone, Copy)]
enum PlaylistItem {
    NewPlaylist,
    AllTracks,
    Gap,
    GroupHeader(usize),
    Playlist { row_ix: usize, indented: bool },
    DropEnd,
}

struct PlaylistRowData {
    summary: music_library::PlaylistSummary,
    name: SharedString,
    count_label: SharedString,
    subtitle: Option<SharedString>,
    custom_cover: Option<Arc<Image>>,
    auto_covers: Vec<Arc<Image>>,
}

impl PlaylistRowData {
    fn new(
        summary: &music_library::PlaylistSummary,
        cover_ids: &HashMap<i64, Vec<i64>>,
        cache: &mut CoverArtCache,
        library: &LibraryService,
    ) -> Self {
        let custom_cover = summary
            .cover_art_id
            .and_then(|id| cache.get_small(Some(id), library));
        let auto_covers = cover_ids
            .get(&summary.id)
            .into_iter()
            .flat_map(|ids| ids.iter())
            .filter_map(|&id| cache.get_small(Some(id), library))
            .collect();
        let subtitle = summary.file_path.as_deref().map(|path| {
            Path::new(path)
                .parent()
                .and_then(Path::file_name)
                .map(|name| SharedString::from(name.to_string_lossy().into_owned()))
                .unwrap_or_default()
        });
        Self {
            summary: summary.clone(),
            name: summary.name.clone().into(),
            count_label: tr().n_tracks(summary.track_count).into(),
            subtitle,
            custom_cover,
            auto_covers,
        }
    }
}

struct GroupRowData {
    group: music_library::PlaylistGroup,
    name: SharedString,
    count_label: SharedString,
    collapsed: bool,
}

#[derive(Clone, Copy)]
struct PlaylistRowParams {
    border: Hsla,
    list_hover: Hsla,
    muted_fg: Hsla,
    foreground: Hsla,
    placeholder_bg: Hsla,
    icon_btn_hover: Hsla,
}

const PLAYLISTS_GAP: f32 = 12.;
const HEADER_ROW_HEIGHT: f32 = 48.;
const GROUP_HEADER_HEIGHT: f32 = 38.;
const PLAYLIST_ROW_HEIGHT: f32 = 56.;
const COVER_SIZE: f32 = 40.;
const ROW_ACTION_SIZE: f32 = 28.;
const ACTIONS_HEIGHT: f32 = 40.;
const ACTIONS_PADDING: f32 = 8.;
const GROUP_INDENT: f32 = 20.;
const DROP_END_HEIGHT: f32 = 36.;

pub struct PlaylistsView {
    playlists_all: Vec<music_library::PlaylistSummary>,
    groups_all: Vec<music_library::PlaylistGroup>,
    cover_ids: HashMap<i64, Vec<i64>>,
    collapsed_groups: HashSet<i64>,
    all_tracks_count: i64,
    all_tracks_count_label: SharedString,
    row_data: Vec<PlaylistRowData>,
    group_rows: Vec<GroupRowData>,
    items: Vec<PlaylistItem>,
    filter: String,
    matcher: Matcher,
    creating: bool,
    create_has_text: bool,
    create_input: Entity<InputState>,
    pending_delete_id: Option<i64>,
    item_sizes: Rc<Vec<Size<Pixels>>>,
    scroll_handle: VirtualListScrollHandle,
    folder_playlists: bool,
    import: Entity<PlaylistImport>,
    mini_slot: MiniSlot,
    queue_source: QueueSource,
    has_current_track: bool,
    is_playing: bool,
    _subscription: Subscription,
    _engine_subscription: Subscription,
    _status_subscription: Subscription,
    _create_subscription: Subscription,
    _settings_observer: Subscription,
}

impl PlaylistsView {
    pub fn new(mini_slot: MiniSlot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let services = cx.global::<Services>();
        let library_event_bus = services.library_event_bus.clone();
        let engine_event_bus = services.engine_event_bus.clone();
        let playback_status = services.playback_status.clone();
        let (queue_source, has_current_track) = {
            let queue = services.playback_queue.borrow();
            (queue.source(), queue.current_track().is_some())
        };
        let is_playing = services.is_playing.load(Ordering::Relaxed);

        let create_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr().new_playlist_name.clone()));

        let create_subscription = cx.subscribe(
            &create_input,
            |this, input, event: &InputEvent, cx| match event {
                InputEvent::PressEnter { .. } => this.commit_create(cx),
                InputEvent::Change => {
                    let has_text = !input.read(cx).value().trim().is_empty();
                    if this.create_has_text != has_text {
                        this.create_has_text = has_text;
                        cx.notify();
                    }
                }
                InputEvent::Blur if input.read(cx).value().trim().is_empty() => {
                    this.cancel_create(cx)
                }
                _ => {}
            },
        );

        let (playlists_all, groups_all, cover_ids, all_tracks_count) = {
            let library = &cx.global::<Services>().library;
            (
                library.playlists(),
                library.playlist_groups(),
                library.playlist_cover_ids(),
                library.track_count(),
            )
        };
        let all_tracks_count_label: SharedString = tr().n_tracks(all_tracks_count).into();

        let (folder_playlists, collapsed_groups) = {
            let store = cx.global::<SettingsStore>();
            (
                store.folder_playlists(),
                store
                    .collapsed_playlist_groups()
                    .iter()
                    .copied()
                    .collect::<HashSet<_>>(),
            )
        };

        let subscription = cx.subscribe(&library_event_bus, |this, _, event: &LibraryEvent, cx| {
            let refresh = matches!(
                event,
                LibraryEvent::PlaylistsChanged
                    | LibraryEvent::PlaylistTracksChanged { .. }
                    | LibraryEvent::CatalogChanged
            );
            if refresh {
                this.reload_from_library(cx);
            } else if matches!(event, LibraryEvent::QueueChanged) {
                this.sync_playback_state(cx);
            }
        });

        let engine_subscription =
            cx.subscribe(&engine_event_bus, |this, _, event: &EngineEvent, cx| {
                if matches!(
                    event,
                    EngineEvent::Playing
                        | EngineEvent::Paused
                        | EngineEvent::Stopped
                        | EngineEvent::TrackEnded
                        | EngineEvent::Loaded { .. }
                        | EngineEvent::Error(_)
                ) {
                    this.sync_playback_state(cx);
                }
            });

        let status_subscription =
            cx.subscribe(&playback_status, |this, _, _: &StatusChanged, cx| {
                this.sync_playback_state(cx);
            });

        let settings_observer = cx.observe_global::<SettingsStore>(|this: &mut Self, cx| {
            let store = cx.global::<SettingsStore>();
            let folder_playlists = store.folder_playlists();
            let collapsed: HashSet<i64> =
                store.collapsed_playlist_groups().iter().copied().collect();
            let mut changed = false;
            if this.folder_playlists != folder_playlists {
                this.folder_playlists = folder_playlists;
                changed = true;
            }
            if this.collapsed_groups != collapsed {
                this.collapsed_groups = collapsed;
                this.recompute_visible(cx);
                changed = true;
            }
            if changed {
                cx.notify();
            }
        });
        let import = cx.new(PlaylistImport::new);

        let mut this = Self {
            playlists_all,
            groups_all,
            cover_ids,
            collapsed_groups,
            all_tracks_count,
            all_tracks_count_label,
            row_data: Vec::new(),
            group_rows: Vec::new(),
            items: Vec::new(),
            filter: String::new(),
            matcher: Matcher::new(Config::DEFAULT),
            creating: false,
            create_has_text: false,
            create_input,
            pending_delete_id: None,
            item_sizes: Rc::new(Vec::new()),
            scroll_handle: VirtualListScrollHandle::new(),
            folder_playlists,
            import,
            mini_slot,
            queue_source,
            has_current_track,
            is_playing,
            _subscription: subscription,
            _engine_subscription: engine_subscription,
            _status_subscription: status_subscription,
            _create_subscription: create_subscription,
            _settings_observer: settings_observer,
        };
        this.recompute_visible(cx);
        this
    }

    fn sync_playback_state(&mut self, cx: &mut Context<Self>) {
        let services = cx.global::<Services>();
        let (source, has_track) = {
            let queue = services.playback_queue.borrow();
            (queue.source(), queue.current_track().is_some())
        };
        let playing = services.is_playing.load(Ordering::Relaxed);
        if (source, has_track, playing)
            != (self.queue_source, self.has_current_track, self.is_playing)
        {
            self.queue_source = source;
            self.has_current_track = has_track;
            self.is_playing = playing;
            cx.notify();
        }
    }

    fn reload_from_library(&mut self, cx: &mut Context<Self>) {
        let library = cx.global::<Services>().library.clone();
        self.playlists_all = library.playlists();
        self.groups_all = library.playlist_groups();
        self.cover_ids = library.playlist_cover_ids();
        self.all_tracks_count = library.track_count();
        self.all_tracks_count_label = tr().n_tracks(self.all_tracks_count).into();
        if let Some(id) = self.pending_delete_id
            && !self.playlists_all.iter().any(|p| p.id == id)
        {
            self.pending_delete_id = None;
        }
        self.recompute_visible(cx);
        cx.notify();
    }

    pub fn set_filter(&mut self, query: &str, cx: &mut Context<Self>) {
        let trimmed = query.trim().to_string();
        if trimmed == self.filter {
            return;
        }
        self.filter = trimmed;
        self.recompute_visible(cx);
        self.scroll_handle
            .scroll_to_item(0, gpui::ScrollStrategy::Top);
        cx.notify();
    }

    fn recompute_visible(&mut self, cx: &mut Context<Self>) {
        let services = cx.global::<Services>();
        let library = services.library.clone();
        let mut cache = services.cover_art_cache.borrow_mut();

        let header = size(px(0.), px(HEADER_ROW_HEIGHT));
        let mut items = vec![PlaylistItem::NewPlaylist];
        let mut sizes = vec![header];
        if self.all_tracks_count > 0 {
            items.push(PlaylistItem::AllTracks);
            sizes.push(header);
        }
        items.push(PlaylistItem::Gap);
        sizes.push(size(px(0.), px(PLAYLISTS_GAP)));

        self.group_rows.clear();

        if self.filter.is_empty() {
            self.row_data = self
                .playlists_all
                .iter()
                .map(|p| PlaylistRowData::new(p, &self.cover_ids, &mut cache, &library))
                .collect();

            let known_groups: HashSet<i64> = self.groups_all.iter().map(|g| g.id).collect();

            // 1. Pinned playlists always appear at the top (omitted from groups so they never duplicate).
            for (row_ix, row) in self.row_data.iter().enumerate() {
                if row.summary.pinned {
                    items.push(PlaylistItem::Playlist {
                        row_ix,
                        indented: false,
                    });
                    sizes.push(size(px(0.), px(PLAYLIST_ROW_HEIGHT + 1.)));
                }
            }

            // 2. Playlist groups and their non-pinned members.
            for group in &self.groups_all {
                let members: Vec<usize> = self
                    .row_data
                    .iter()
                    .enumerate()
                    .filter(|(_, row)| {
                        !row.summary.pinned && row.summary.group_id == Some(group.id)
                    })
                    .map(|(ix, _)| ix)
                    .collect();
                let collapsed = self.collapsed_groups.contains(&group.id);
                let group_ix = self.group_rows.len();
                self.group_rows.push(GroupRowData {
                    group: group.clone(),
                    name: group.name.clone().into(),
                    count_label: format!("{}", members.len()).into(),
                    collapsed,
                });
                items.push(PlaylistItem::GroupHeader(group_ix));
                sizes.push(size(px(0.), px(GROUP_HEADER_HEIGHT + 1.)));
                if !collapsed {
                    for row_ix in members {
                        items.push(PlaylistItem::Playlist {
                            row_ix,
                            indented: true,
                        });
                        sizes.push(size(px(0.), px(PLAYLIST_ROW_HEIGHT + 1.)));
                    }
                }
            }

            // 3. Ungrouped non-pinned playlists.
            for (row_ix, row) in self.row_data.iter().enumerate() {
                if !row.summary.pinned
                    && row
                        .summary
                        .group_id
                        .is_none_or(|gid| !known_groups.contains(&gid))
                {
                    items.push(PlaylistItem::Playlist {
                        row_ix,
                        indented: false,
                    });
                    sizes.push(size(px(0.), px(PLAYLIST_ROW_HEIGHT + 1.)));
                }
            }

            if !self.row_data.is_empty() {
                items.push(PlaylistItem::DropEnd);
                sizes.push(size(px(0.), px(DROP_END_HEIGHT)));
            }
        } else {
            let matching_groups: HashSet<i64> = fuzzy_sorted(
                &mut self.matcher,
                &self.filter,
                self.groups_all.iter().map(|g| (g.id, g.name.as_str())),
            )
            .into_iter()
            .collect();

            let mut matched_indices = fuzzy_sorted(
                &mut self.matcher,
                &self.filter,
                self.playlists_all
                    .iter()
                    .enumerate()
                    .map(|(ix, p)| (ix, p.name.as_str())),
            );
            if !matching_groups.is_empty() {
                let mut seen: HashSet<usize> = matched_indices.iter().copied().collect();
                for (ix, playlist) in self.playlists_all.iter().enumerate() {
                    if let Some(gid) = playlist.group_id
                        && matching_groups.contains(&gid)
                        && seen.insert(ix)
                    {
                        matched_indices.push(ix);
                    }
                }
            }
            self.row_data = matched_indices
                .into_iter()
                .map(|ix| {
                    PlaylistRowData::new(
                        &self.playlists_all[ix],
                        &self.cover_ids,
                        &mut cache,
                        &library,
                    )
                })
                .collect();

            for row_ix in 0..self.row_data.len() {
                items.push(PlaylistItem::Playlist {
                    row_ix,
                    indented: false,
                });
                sizes.push(size(px(0.), px(PLAYLIST_ROW_HEIGHT + 1.)));
            }
        }

        self.items = items;
        self.item_sizes = Rc::new(sizes);
    }

    fn toggle_group_collapsed(&mut self, group_id: i64, cx: &mut Context<Self>) {
        let collapsed = !self.collapsed_groups.contains(&group_id);
        if collapsed {
            self.collapsed_groups.insert(group_id);
        } else {
            self.collapsed_groups.remove(&group_id);
        }
        if let Err(e) = cx
            .global_mut::<SettingsStore>()
            .set_playlist_group_collapsed(group_id, collapsed)
        {
            crate::settings_store::notify_save_error(cx, e);
        }
        self.recompute_visible(cx);
        cx.notify();
    }

    fn start_create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.creating = true;
        self.create_has_text = false;
        self.create_input.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    fn cancel_create(&mut self, cx: &mut Context<Self>) {
        if !self.creating {
            return;
        }
        self.creating = false;
        cx.notify();
    }

    fn commit_create(&mut self, cx: &mut Context<Self>) {
        let name = self.create_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            return;
        }
        cx.global::<Services>().library.create_playlist(&name);
        self.creating = false;
        cx.notify();
    }

    fn toggle_folder_playlists(&mut self, cx: &mut Context<Self>) {
        let enabled = !self.folder_playlists;
        if let Err(e) = cx
            .global_mut::<SettingsStore>()
            .set_folder_playlists(enabled)
        {
            crate::settings_store::notify_save_error(cx, e);
        }
        cx.global::<Services>()
            .library
            .set_folder_playlists(enabled);
        self.folder_playlists = enabled;
        cx.notify();
    }
}

impl EventEmitter<PlaylistSelectedEvent> for PlaylistsView {}
impl EventEmitter<AllTracksSelectedEvent> for PlaylistsView {}

impl Render for PlaylistsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let params = PlaylistRowParams {
            border: Colors::border(cx),
            list_hover: Colors::list_hover(cx),
            muted_fg: Colors::muted_foreground(cx),
            foreground: Colors::foreground(cx),
            placeholder_bg: Colors::secondary(cx),
            icon_btn_hover: Colors::accent(cx),
        };
        let can_merge = self.playlists_all.len() >= 2;
        let actions = actions_row(self.folder_playlists, can_merge, cx);

        let has_list_rows = self.items.iter().any(|item| {
            matches!(
                item,
                PlaylistItem::GroupHeader(_) | PlaylistItem::Playlist { .. }
            )
        });

        if !has_list_rows {
            let show_empty_state =
                self.playlists_all.is_empty() && self.groups_all.is_empty() && !self.creating;
            let new_row = (!show_empty_state).then(|| new_playlist_row(self, &params, cx));
            let all_tracks = (self.all_tracks_count > 0).then(|| all_tracks_row(self, &params, cx));
            let body = if show_empty_state {
                empty_state(params.muted_fg, cx).into_any_element()
            } else if self.playlists_all.is_empty() && self.groups_all.is_empty() {
                div().into_any_element()
            } else {
                div()
                    .px_4()
                    .py_2()
                    .text_sm()
                    .text_color(params.muted_fg)
                    .child(tr().no_playlists_match.clone())
                    .into_any_element()
            };
            return v_flex()
                .size_full()
                .child(actions)
                .children(new_row)
                .children(all_tracks)
                .child(body);
        }

        let item_sizes = self.item_sizes.clone();
        v_flex()
            .size_full()
            .child(mini::clear_on_prepaint(self.mini_slot.clone()))
            .child(actions)
            .child(
                v_flex()
                    .relative()
                    .flex_1()
                    .child(
                        v_virtual_list(
                            cx.entity().clone(),
                            "playlists_list",
                            item_sizes,
                            move |view, visible_range, _window, cx| {
                                visible_range
                                    .map(|ix| match view.items[ix] {
                                        PlaylistItem::NewPlaylist => {
                                            new_playlist_row(view, &params, cx)
                                        }
                                        PlaylistItem::AllTracks => {
                                            all_tracks_row(view, &params, cx)
                                        }
                                        PlaylistItem::Gap => {
                                            div().w_full().h(px(PLAYLISTS_GAP)).into_any_element()
                                        }
                                        PlaylistItem::GroupHeader(group_ix) => {
                                            group_header_row(view, group_ix, &params, cx)
                                        }
                                        PlaylistItem::Playlist { row_ix, indented } => {
                                            playlist_row(view, ix, row_ix, indented, &params, cx)
                                        }
                                        PlaylistItem::DropEnd => drop_end_row(cx),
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

fn actions_row(
    folder_playlists: bool,
    can_merge: bool,
    cx: &mut Context<PlaylistsView>,
) -> gpui::AnyElement {
    let strings = playlist_import_strings();
    let feature_strings = playlist_features_strings();
    let folder_tooltip = if folder_playlists {
        strings.folder_hide.clone()
    } else {
        strings.folder_show.clone()
    };
    h_flex()
        .w_full()
        .h(px(ACTIONS_HEIGHT))
        .flex_shrink_0()
        .px(px(ACTIONS_PADDING))
        .gap_1()
        .items_center()
        .justify_end()
        .child(
            Button::new("playlists-merge")
                .ghost()
                .rounded_full()
                .disabled(!can_merge)
                .icon(Icon::default().path("icons/merge.svg"))
                .tooltip(feature_strings.merge_playlists_tooltip.clone())
                .on_click(|_, window, cx| {
                    open_merge_playlists_dialog(None, window, cx);
                }),
        )
        .child(
            Button::new("playlists-new-group")
                .ghost()
                .rounded_full()
                .icon(Icon::default().path("icons/folder.svg"))
                .tooltip(feature_strings.new_group_tooltip.clone())
                .on_click(|_, window, cx| {
                    open_create_group_dialog(None, window, cx);
                }),
        )
        .child(
            Button::new("playlists-folder-files")
                .ghost()
                .rounded_full()
                .selected(folder_playlists)
                .icon(Icon::default().path("icons/folder-playlist.svg"))
                .tooltip(folder_tooltip)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_folder_playlists(cx))),
        )
        .child(
            Button::new("playlists-import")
                .ghost()
                .rounded_full()
                .icon(Icon::default().path("icons/import.svg"))
                .tooltip(strings.import_tooltip.clone())
                .on_click(cx.listener(|this, _, window, cx| {
                    playlist_import::open(this.import.clone(), window, cx);
                })),
        )
        .child(
            Button::new("playlists-ai")
                .ghost()
                .rounded_full()
                .icon(Icon::default().path("icons/sparkles.svg"))
                .native_tooltip(strings.ai_tooltip.clone())
                .on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(crate::tools::OpenAiPlaylist), cx);
                }),
        )
        .into_any_element()
}

fn new_playlist_row(
    view: &PlaylistsView,
    p: &PlaylistRowParams,
    cx: &mut Context<PlaylistsView>,
) -> gpui::AnyElement {
    let row = h_flex()
        .id("playlists-new")
        .w_full()
        .h(px(HEADER_ROW_HEIGHT))
        .flex_shrink_0()
        .px_4()
        .gap_3()
        .items_center()
        .border_b(px(1.))
        .border_color(p.border)
        .child(
            svg()
                .path("icons/s1-plus.svg")
                .size(px(20.))
                .text_color(p.muted_fg),
        );

    if view.creating {
        return row
            .on_action(cx.listener(|this, _: &input::Escape, _, cx| this.cancel_create(cx)))
            .child(
                div().flex_1().child(
                    Input::new(&view.create_input)
                        .small()
                        .appearance(false)
                        .cleanable(false),
                ),
            )
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        create_row_button(
                            "playlists-new-confirm",
                            "icons/check.svg",
                            tr().create.clone(),
                            if view.create_has_text {
                                Colors::primary(cx)
                            } else {
                                p.muted_fg.opacity(0.5)
                            },
                            p.icon_btn_hover,
                            view.create_has_text,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.commit_create(cx))),
                    )
                    .child(
                        create_row_button(
                            "playlists-new-cancel",
                            "icons/s1-x.svg",
                            tr().cancel.clone(),
                            p.muted_fg,
                            p.icon_btn_hover,
                            true,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_create(cx))),
                    ),
            )
            .into_any_element();
    }

    row.cursor_pointer()
        .hover(|s| s.bg(p.list_hover))
        .child(
            div()
                .flex_1()
                .text_color(p.muted_fg)
                .child(tr().new_playlist.clone()),
        )
        .on_click(cx.listener(|this, _, window, cx| this.start_create(window, cx)))
        .into_any_element()
}

fn create_row_button(
    id: &'static str,
    icon: &'static str,
    tooltip: SharedString,
    icon_color: Hsla,
    hover_bg: Hsla,
    enabled: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .size(px(ROW_ACTION_SIZE))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .when(enabled, |d| {
            d.cursor_pointer().hover(move |s| s.bg(hover_bg))
        })
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .child(svg().path(icon).size(px(16.)).text_color(icon_color))
}

fn empty_state(muted_fg: Hsla, cx: &mut Context<PlaylistsView>) -> gpui::Div {
    v_flex()
        .flex_1()
        .items_center()
        .justify_center()
        .gap_3()
        .px_8()
        .pb_16()
        .child(
            svg()
                .path("icons/s1-playlists.svg")
                .size(px(40.))
                .text_color(muted_fg),
        )
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(tr().no_playlists_yet.clone()),
        )
        .child(
            div()
                .max_w(px(360.))
                .text_sm()
                .text_center()
                .text_color(muted_fg)
                .child(tr().playlists_empty_hint.clone()),
        )
        .child(
            div().pt_2().child(
                Button::new("playlists-empty-create")
                    .primary()
                    .small()
                    .icon(Icon::default().path("icons/s1-plus.svg"))
                    .label(tr().new_playlist.clone())
                    .on_click(cx.listener(|this, _, window, cx| this.start_create(window, cx))),
            ),
        )
}

fn all_tracks_row(
    view: &PlaylistsView,
    p: &PlaylistRowParams,
    cx: &mut Context<PlaylistsView>,
) -> gpui::AnyElement {
    h_flex()
        .w_full()
        .h(px(HEADER_ROW_HEIGHT))
        .flex_shrink_0()
        .px_4()
        .gap_3()
        .items_center()
        .border_b(px(1.))
        .border_color(p.border)
        .cursor_pointer()
        .hover(|s| s.bg(p.list_hover))
        .child(
            svg()
                .path("icons/placeholder-notes.svg")
                .size(px(20.))
                .text_color(p.foreground),
        )
        .child(
            div()
                .flex_1()
                .overflow_hidden()
                .text_ellipsis()
                .child(tr().all_tracks.clone()),
        )
        .child(
            div()
                .text_sm()
                .text_color(p.muted_fg)
                .child(view.all_tracks_count_label.clone()),
        )
        .child(div().size(px(ROW_ACTION_SIZE)))
        .id("playlists-all-tracks")
        .on_click(cx.listener(|_, _, _, cx| {
            cx.emit(AllTracksSelectedEvent);
        }))
        .into_any_element()
}

fn drop_end_row(cx: &mut Context<PlaylistsView>) -> gpui::AnyElement {
    div()
        .id("playlists-drop-end")
        .w_full()
        .h(px(DROP_END_HEIGHT))
        .drag_over::<DraggedPlaylist>(|style, drag, _, cx| {
            if drag.pinned {
                return style;
            }
            style.border_t_2().border_color(Colors::drag_border(cx))
        })
        .on_drop(cx.listener(|_this, drag: &DraggedPlaylist, _, cx| {
            if drag.pinned {
                return;
            }
            cx.global::<Services>().library.move_playlist(
                drag.playlist_id,
                false,
                None,
                None,
                true,
            );
        }))
        .into_any_element()
}

fn group_header_row(
    view: &PlaylistsView,
    group_ix: usize,
    p: &PlaylistRowParams,
    cx: &mut Context<PlaylistsView>,
) -> gpui::AnyElement {
    let row = &view.group_rows[group_ix];
    let group_id = row.group.id;
    let can_drop = view.filter.is_empty();
    let chevron = if row.collapsed {
        "icons/s1-arrow-right.svg"
    } else {
        "icons/chevron-down.svg"
    };
    let el = h_flex()
        .id(ElementId::NamedInteger("pl-group".into(), group_id as u64))
        .w_full()
        .h(px(GROUP_HEADER_HEIGHT))
        .px_4()
        .gap_2()
        .items_center()
        .border_b(px(1.))
        .border_color(p.border)
        .cursor_pointer()
        .hover(|s| s.bg(p.list_hover))
        .child(
            svg()
                .path(chevron)
                .size(px(14.))
                .flex_shrink_0()
                .text_color(p.muted_fg),
        )
        .child(
            svg()
                .path("icons/folder.svg")
                .size(px(16.))
                .flex_shrink_0()
                .text_color(p.muted_fg),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .overflow_hidden()
                .text_ellipsis()
                .child(row.name.clone()),
        )
        .child(
            div()
                .text_xs()
                .text_color(p.muted_fg)
                .child(row.count_label.clone()),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.toggle_group_collapsed(group_id, cx);
        }))
        .when(can_drop, |el| {
            el.drag_over::<DraggedPlaylist>(|style, drag, _, cx| {
                if drag.pinned {
                    return style;
                }
                style
                    .bg(Colors::list_hover(cx))
                    .border_b_2()
                    .border_color(Colors::drag_border(cx))
            })
            .on_drop(cx.listener(move |_this, drag: &DraggedPlaylist, _, cx| {
                if drag.pinned {
                    return;
                }
                cx.global::<Services>().library.move_playlist(
                    drag.playlist_id,
                    false,
                    Some(group_id),
                    None,
                    false,
                );
            }))
        });
    group_header_context_menu(el, row.group.clone()).into_any_element()
}

fn playlist_row(
    view: &mut PlaylistsView,
    item_ix: usize,
    row_ix: usize,
    indented: bool,
    p: &PlaylistRowParams,
    cx: &mut Context<PlaylistsView>,
) -> gpui::AnyElement {
    let row = &view.row_data[row_ix];
    let playlist_id = row.summary.id;
    let count_label = row.count_label.clone();
    let pending_delete = view.pending_delete_id == Some(playlist_id);
    let file_backed = row.summary.file_path.is_some();
    let pinned = row.summary.pinned;
    let target_group_id = if indented { row.summary.group_id } else { None };
    let can_reorder = view.filter.is_empty() && !pending_delete;
    let drag_name = row.name.clone();
    let subtitle = row.subtitle.clone();
    let summary_for_edit = row.summary.clone();
    let covers_for_edit = row.auto_covers.clone();
    let menu = PlaylistMenu {
        summary: row.summary.clone(),
        auto_covers: row.auto_covers.clone(),
    };

    let cover = cover_mosaic(
        row.custom_cover.as_ref(),
        &row.auto_covers,
        COVER_SIZE,
        1.5,
        6.,
        3.,
        p.placeholder_bg,
        p.muted_fg,
    );

    let appearance_desc = describe_overrides(
        row.summary.theme_override.as_deref(),
        row.summary.spectrum_override.as_deref(),
    );
    let summary_for_appearance = row.summary.clone();
    let primary_color = Colors::primary(cx);

    let title_line = h_flex()
        .gap_1p5()
        .items_center()
        .min_w(px(0.))
        .child(
            div()
                .overflow_hidden()
                .text_ellipsis()
                .child(row.name.clone()),
        )
        .when(pinned, |line| {
            line.child(
                svg()
                    .path("icons/s1-pin.svg")
                    .size(px(12.))
                    .flex_shrink_0()
                    .text_color(p.muted_fg),
            )
        })
        .when_some(appearance_desc, |line, desc| {
            let tip: SharedString = desc.into();
            line.child(
                div()
                    .id(ElementId::NamedInteger(
                        "pl-theme-badge".into(),
                        playlist_id as u64,
                    ))
                    .flex_shrink_0()
                    .p(px(2.))
                    .rounded_full()
                    .cursor_pointer()
                    .hover(|s| s.bg(p.icon_btn_hover))
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| {
                        open_playlist_appearance_dialog(summary_for_appearance.clone(), window, cx);
                    })
                    .child(
                        svg()
                            .path("icons/palette.svg")
                            .size(px(12.))
                            .text_color(primary_color),
                    ),
            )
        });

    let name: gpui::AnyElement = match subtitle {
        Some(folder) => v_flex()
            .flex_1()
            .min_w(px(0.))
            .child(title_line)
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .child(
                        svg()
                            .path("icons/folder-playlist.svg")
                            .size(px(11.))
                            .flex_shrink_0()
                            .text_color(p.muted_fg),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted_fg)
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(folder),
                    ),
            )
            .into_any_element(),
        None => div()
            .flex_1()
            .min_w(px(0.))
            .child(title_line)
            .into_any_element(),
    };

    let edit_tooltip = playlist_features_strings().edit_name_and_cover.clone();
    let pencil_button = div()
        .id(ElementId::NamedInteger(
            "pl-edit".into(),
            playlist_id as u64,
        ))
        .size(px(ROW_ACTION_SIZE))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .opacity(0.)
        .group_hover(LIKE_ROW_GROUP, |s| s.opacity(1.))
        .hover(|s| s.bg(p.icon_btn_hover))
        .tooltip(move |window, cx| Tooltip::new(edit_tooltip.clone()).build(window, cx))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, window, cx| {
            open_edit_playlist_dialog(
                summary_for_edit.clone(),
                covers_for_edit.clone(),
                window,
                cx,
            );
        })
        .child(
            svg()
                .path("icons/s1-pencil.svg")
                .size(px(15.))
                .text_color(p.foreground),
        );

    let trash_button = div()
        .id(ElementId::NamedInteger(
            "pl-trash".into(),
            playlist_id as u64,
        ))
        .size(px(ROW_ACTION_SIZE))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .when(!pending_delete, |d| {
            d.opacity(0.).group_hover(LIKE_ROW_GROUP, |s| s.opacity(1.))
        })
        .hover(|s| s.bg(p.icon_btn_hover))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |this, _, _, cx| {
            this.pending_delete_id = Some(playlist_id);
            cx.notify();
        }))
        .child(
            svg()
                .path("icons/s1-trash.svg")
                .size(px(15.))
                .text_color(p.foreground),
        );

    let waveform_state = resolve_playlist_waveform_state(
        playlist_id,
        view.queue_source,
        view.has_current_track,
        view.is_playing,
    );
    let waveform_el = waveform_state.map(|state| {
        let live = state == PlaylistWaveformState::Playing && mini::available(cx);
        let slot = view.mini_slot.clone();
        let inner = if live {
            mini::waveform_placeholder(slot).into_any_element()
        } else {
            let is_playing_static = state == PlaylistWaveformState::Playing;
            canvas(
                |_, _, _| {},
                move |bounds, (), window, cx| {
                    playlist_waveform::paint_settled(is_playing_static, bounds, window, cx);
                },
            )
            .size_full()
            .into_any_element()
        };
        div()
            .w(px(WAVEFORM_WIDTH))
            .h(px(WAVEFORM_HEIGHT))
            .flex_shrink_0()
            .overflow_hidden()
            .child(inner)
    });

    let left_pad = if indented { 16. + GROUP_INDENT } else { 16. };
    let row_el = h_flex()
        .group(LIKE_ROW_GROUP)
        .w_full()
        .h(px(PLAYLIST_ROW_HEIGHT))
        .pl(px(left_pad))
        .pr_4()
        .gap_3()
        .items_center()
        .border_b(px(1.))
        .border_color(p.border)
        .hover(|s| s.bg(p.list_hover))
        .child(cover)
        .child(name)
        .children(waveform_el)
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_sm()
                .text_color(p.muted_fg)
                .child(count_label),
        )
        .when(pending_delete, |row| {
            let pid = playlist_id;
            row.child(
                h_flex()
                    .gap_2()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        Button::new(ElementId::NamedInteger("pl-del-confirm".into(), pid as u64))
                            .danger()
                            .compact()
                            .label(tr().delete.clone())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.global::<Services>().library.delete_playlist(pid);
                                this.pending_delete_id = None;
                            })),
                    )
                    .child(
                        Button::new(ElementId::NamedInteger("pl-del-cancel".into(), pid as u64))
                            .ghost()
                            .compact()
                            .label(tr().cancel.clone())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.pending_delete_id = None;
                                cx.notify();
                            })),
                    ),
            )
        })
        .when(!pending_delete, |row| {
            let trailing = if file_backed {
                div().size(px(ROW_ACTION_SIZE)).into_any_element()
            } else {
                trash_button.into_any_element()
            };
            row.child(pencil_button).child(trailing)
        })
        .id(ElementId::Integer(playlist_id as u64))
        .on_click(cx.listener(move |this, _, _, cx| {
            if this.pending_delete_id.is_some() {
                return;
            }
            if let Some(playlist) = this
                .playlists_all
                .iter()
                .find(|p| p.id == playlist_id)
                .cloned()
            {
                cx.emit(PlaylistSelectedEvent { playlist });
            }
        }))
        .when(can_reorder, |row| {
            row.on_drag(
                DraggedPlaylist {
                    playlist_id,
                    pinned,
                    visual_ix: item_ix,
                    name: drag_name,
                },
                |drag, _, _, cx| {
                    cx.stop_propagation();
                    cx.new(|_| drag.clone())
                },
            )
            .drag_over::<DraggedPlaylist>(move |style, drag, _, cx| {
                if drag.playlist_id == playlist_id || drag.pinned != pinned {
                    return style;
                }
                let style = if drag.visual_ix < item_ix {
                    style.border_b_2()
                } else {
                    style.border_t_2().border_b(px(0.))
                };
                style.border_color(Colors::drag_border(cx))
            })
            .on_drop(cx.listener(move |_this, drag: &DraggedPlaylist, _, cx| {
                if drag.playlist_id == playlist_id || drag.pinned != pinned {
                    return;
                }
                let insert_after = drag.visual_ix < item_ix;
                cx.global::<Services>().library.move_playlist(
                    drag.playlist_id,
                    pinned,
                    target_group_id,
                    Some(playlist_id),
                    insert_after,
                );
            }))
        });
    playlist_context_menu(row_el, menu).into_any_element()
}
