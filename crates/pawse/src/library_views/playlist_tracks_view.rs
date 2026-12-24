use std::rc::Rc;

use audio_engine::EngineEvent;
use gpui::prelude::FluentBuilder;
use gpui::{
    AppContext, Context, ElementId, FontWeight, InteractiveElement, IntoElement, ParentElement,
    Pixels, Render, SharedString, Size, StatefulInteractiveElement, Styled, Subscription, Window,
    div, px, rems, size, svg,
};
use gpui_component::{
    VirtualListScrollHandle, h_flex,
    menu::ContextMenuExt,
    scroll::{ScrollableElement, ScrollbarAxis},
    tooltip::Tooltip,
    v_flex, v_virtual_list,
};
use music_library::AllTracksSort;
use ui_resources::i18n::{track_menu_strings, view_menu_strings};

use crate::theme_colors::Colors;
use crate::track_list::{
    LIKE_ROW_GROUP, MenuPlace, RowButtonColors, TrackMenu, add_to_playlist_button,
    add_to_queue_button, all_tracks_sort_label, build_all_tracks_sort_menu, like_button,
    remove_from_playlist_button, track_context_menu, track_duration, view_action,
};
use nucleo_matcher::{Config, Matcher};
use ui_components::cover_thumb::cover_thumb;

use crate::library_service::{LibraryEvent, LibraryService};
use crate::library_views::playlist_appearance_dialog::open_playlist_appearance_dialog;
use crate::library_views::playlist_hero::{self, Hero, HeroColors};
use crate::library_views::track_row::{
    CoverTrackRow, NAME_SHARE, TITLE_MIN_WIDTH, TITLE_SHARE, TrackListPrefs, TrackNames,
    YEAR_COLUMN_WIDTH, build_haystacks, track_columns, unavailable_label,
};
use crate::localization::{LangChanged, tr};
use crate::playback_queue::QueueSource;
use crate::playlist_appearance::describe_overrides;
use crate::services::Services;
use crate::settings_store::SettingsStore;
use crate::spectrum_view::mini::{self, MiniSlot};
use app_core::fuzzy::fuzzy_sorted;

const TOP_PADDING: f32 = 12.;
const COLUMN_HEADER_HEIGHT: f32 = 30.;
const TRACK_ROW_HEIGHT: f32 = 44.;
const COVER_SIZE: f32 = 32.;

#[derive(Clone)]
struct DraggedPlaylistTrack {
    from_pos: usize,
    title: SharedString,
}

impl Render for DraggedPlaylistTrack {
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
enum Item {
    TopPadding,
    Header,
    ColumnHeader,
    Track(usize),
}

pub struct PlaylistTracksView {
    name: SharedString,
    source: QueueSource,
    editable: bool,
    all_tracks_sort: (AllTracksSort, bool),
    tracks_all: Vec<Rc<music_library::Track>>,
    row_data: Vec<CoverTrackRow>,
    names: TrackNames,
    hero: Hero,
    mini_slot: MiniSlot,
    haystacks: Vec<String>,
    prefs: TrackListPrefs,
    unavailable: Option<SharedString>,
    items: Vec<Item>,
    item_sizes: Rc<Vec<Size<Pixels>>>,
    filter: String,
    matcher: Matcher,
    current_track_id: Option<i64>,
    highlighted_ix: Option<usize>,
    is_playing: bool,
    scroll_handle: VirtualListScrollHandle,
    _library_subscription: Subscription,
    _engine_subscription: Subscription,
    _status_subscription: Subscription,
    _lang_subscription: Subscription,
    _settings_observer: Subscription,
}

impl PlaylistTracksView {
    pub fn new(
        name: SharedString,
        source: QueueSource,
        editable: bool,
        mini_slot: MiniSlot,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let services = cx.global::<Services>();
        let library = services.library.clone();
        let library_event_bus = services.library_event_bus.clone();
        let engine_event_bus = services.engine_event_bus.clone();

        let all_tracks_sort = cx.global::<SettingsStore>().all_tracks_sort();
        let tracks_all = load_tracks(source, all_tracks_sort, &library);
        let names = TrackNames::load(&library, &tracks_all);
        let haystacks = build_haystacks(&tracks_all, &names.artists);
        let prefs = TrackListPrefs::read(cx.global::<SettingsStore>());
        let custom_cover_id = playlist_cover_id(source, &library);
        let cover_cache = services.cover_art_cache.clone();
        let current_track_id = services
            .playback_queue
            .borrow()
            .current_track()
            .map(|t| t.id);
        let is_playing = services
            .is_playing
            .load(std::sync::atomic::Ordering::Relaxed);
        let hero = Hero::load(
            &tracks_all,
            &names.artists,
            custom_cover_id,
            &mut cover_cache.borrow_mut(),
            &library,
            cx,
        );

        let library_subscription = cx.subscribe(
            &library_event_bus,
            move |this, _, event: &LibraryEvent, cx| match event {
                LibraryEvent::PlaylistTracksChanged { playlist_id: pid }
                    if source == QueueSource::Playlist(*pid) =>
                {
                    this.reload_tracks(cx);
                }
                LibraryEvent::PlaylistsChanged => {
                    if let QueueSource::Playlist(pid) = source {
                        this.reload_playlist_meta(pid, cx);
                    }
                }
                LibraryEvent::CatalogChanged => {
                    this.reload_tracks(cx);
                }
                LibraryEvent::TrackLikedChanged { .. } | LibraryEvent::LikesImported { .. } => {
                    let Some((ids, liked)) = event.liked_update() else {
                        return;
                    };
                    let mut changed = false;
                    for t in this.tracks_all.iter_mut() {
                        if ids.contains(&t.id) && t.liked != liked {
                            Rc::make_mut(t).liked = liked;
                            changed = true;
                        }
                    }
                    for r in this.row_data.iter_mut() {
                        if ids.contains(&r.base.id) && r.base.liked != liked {
                            r.base.liked = liked;
                        }
                    }
                    if changed {
                        cx.notify();
                    }
                }
                _ => {}
            },
        );

        let lang_event_bus = cx.global::<Services>().lang_event_bus.clone();
        let lang_subscription = cx.subscribe(&lang_event_bus, |this, _, _: &LangChanged, cx| {
            this.unavailable = unavailable_label(&this.tracks_all, this.prefs.unavailable);
            cx.notify();
        });

        let settings_observer = cx.observe_global::<SettingsStore>(|this, cx| {
            let store = cx.global::<SettingsStore>();
            let prefs = TrackListPrefs::read(store);
            let sort = store.all_tracks_sort();
            let sort_changed =
                this.source == QueueSource::AllTracks && sort != this.all_tracks_sort;
            if prefs == this.prefs && !sort_changed {
                return;
            }
            let rows_changed = prefs.unavailable != this.prefs.unavailable;
            this.prefs = prefs;
            if sort_changed {
                this.all_tracks_sort = sort;
                this.highlighted_ix = None;
                this.reload_sorted_all_tracks(cx);
                this.scroll_handle
                    .scroll_to_item(0, gpui::ScrollStrategy::Top);
            } else if rows_changed {
                this.unavailable = unavailable_label(&this.tracks_all, prefs.unavailable);
                this.recompute_visible(cx);
            }
            cx.notify();
        });

        let engine_subscription = cx.subscribe(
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
                _ => {}
            },
        );

        let playback_status = cx.global::<Services>().playback_status.clone();
        let status_subscription = cx.subscribe(
            &playback_status,
            |this, status, _: &crate::playback_status::StatusChanged, cx| {
                let id = status.read(cx).track_id();
                if this.current_track_id != id {
                    this.current_track_id = id;
                    cx.notify();
                }
            },
        );

        let mut this = Self {
            name,
            source,
            editable,
            all_tracks_sort,
            unavailable: unavailable_label(&tracks_all, prefs.unavailable),
            tracks_all,
            row_data: Vec::new(),
            names,
            hero,
            mini_slot,
            haystacks,
            prefs,
            items: Vec::new(),
            item_sizes: Rc::new(Vec::new()),
            filter: String::new(),
            matcher: Matcher::new(Config::DEFAULT),
            current_track_id,
            highlighted_ix: None,
            is_playing,
            scroll_handle: VirtualListScrollHandle::new(),
            _library_subscription: library_subscription,
            _engine_subscription: engine_subscription,
            _status_subscription: status_subscription,
            _lang_subscription: lang_subscription,
            _settings_observer: settings_observer,
        };
        this.recompute_visible(cx);
        this
    }

    fn reload_tracks(&mut self, cx: &mut Context<Self>) {
        let services = cx.global::<Services>();
        let (cover_cache, library) = (services.cover_art_cache.clone(), services.library.clone());
        self.tracks_all = load_tracks(self.source, self.all_tracks_sort, &library);
        self.names = TrackNames::load(&library, &self.tracks_all);
        self.haystacks = build_haystacks(&self.tracks_all, &self.names.artists);
        let custom_cover_id = playlist_cover_id(self.source, &library);
        self.hero = Hero::load(
            &self.tracks_all,
            &self.names.artists,
            custom_cover_id,
            &mut cover_cache.borrow_mut(),
            &library,
            cx,
        );
        self.unavailable = unavailable_label(&self.tracks_all, self.prefs.unavailable);
        self.recompute_visible(cx);
        cx.notify();
    }

    fn reload_sorted_all_tracks(&mut self, cx: &mut Context<Self>) {
        let library = cx.global::<Services>().library.clone();
        self.tracks_all = load_tracks(self.source, self.all_tracks_sort, &library);
        self.names = TrackNames::load(&library, &self.tracks_all);
        self.haystacks = build_haystacks(&self.tracks_all, &self.names.artists);
        self.unavailable = unavailable_label(&self.tracks_all, self.prefs.unavailable);
        self.recompute_visible(cx);
    }

    fn reload_playlist_meta(&mut self, playlist_id: i64, cx: &mut Context<Self>) {
        let services = cx.global::<Services>();
        let (cover_cache, library) = (services.cover_art_cache.clone(), services.library.clone());
        if let Some(summary) = library
            .playlists()
            .into_iter()
            .find(|p| p.id == playlist_id)
        {
            self.name = summary.name.into();
            self.hero.set_custom_cover(
                summary.cover_art_id,
                &mut cover_cache.borrow_mut(),
                &library,
                cx,
            );
            cx.notify();
        }
    }

    fn hero(&self, live: bool, colors: HeroColors, cx: &gpui::App) -> gpui::AnyElement {
        let appearance_action = match self.source {
            QueueSource::Playlist(pid) => cx
                .global::<Services>()
                .library
                .playlists()
                .into_iter()
                .find(|p| p.id == pid)
                .map(|summary| {
                    let custom = describe_overrides(
                        summary.theme_override.as_deref(),
                        summary.spectrum_override.as_deref(),
                    );
                    let has_custom = custom.is_some();
                    let label: SharedString = custom.map(Into::into).unwrap_or_else(|| {
                        ui_resources::i18n::playlist_features_strings()
                            .theme_and_spectrum
                            .clone()
                    });
                    let border = Colors::border(cx);
                    let primary = Colors::primary(cx);
                    let hover_bg = Colors::list_hover(cx);
                    h_flex()
                        .id("playlist-hero-appearance")
                        .mt(px(2.))
                        .px_2()
                        .py(px(2.))
                        .gap_1p5()
                        .items_center()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(if has_custom {
                            primary.opacity(0.55)
                        } else {
                            border
                        })
                        .bg(if has_custom {
                            primary.opacity(0.10)
                        } else {
                            gpui::transparent_black()
                        })
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover_bg))
                        .on_click(move |_, window, cx| {
                            open_playlist_appearance_dialog(summary.clone(), window, cx);
                        })
                        .child(
                            svg()
                                .path("icons/palette.svg")
                                .size(px(12.))
                                .flex_shrink_0()
                                .text_color(if has_custom { primary } else { colors.muted_fg }),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(if has_custom {
                                    colors.foreground
                                } else {
                                    colors.muted_fg
                                })
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(label),
                        )
                        .into_any_element()
                }),
            _ => None,
        };
        playlist_hero::render(
            self.name.clone(),
            self.unavailable.clone(),
            appearance_action,
            &self.hero,
            live.then(|| self.mini_slot.clone()),
            colors,
        )
    }

    fn build_items(count: usize, show_sort_header: bool) -> (Vec<Item>, Vec<Size<Pixels>>) {
        let mut items = vec![Item::TopPadding, Item::Header];
        let mut sizes = vec![
            size(px(300.), px(TOP_PADDING)),
            size(px(300.), px(playlist_hero::HEIGHT)),
        ];
        if show_sort_header {
            items.push(Item::ColumnHeader);
            sizes.push(size(px(300.), px(COLUMN_HEADER_HEIGHT + 1.)));
        }
        for ix in 0..count {
            items.push(Item::Track(ix));
            sizes.push(size(px(300.), px(TRACK_ROW_HEIGHT + 1.)));
        }
        (items, sizes)
    }

    pub fn set_filter(&mut self, query: &str, cx: &mut Context<Self>) {
        let trimmed = query.trim().to_string();
        if trimmed == self.filter {
            return;
        }
        self.filter = trimmed;
        self.highlighted_ix = None;
        self.recompute_visible(cx);
        self.scroll_handle
            .scroll_to_item(0, gpui::ScrollStrategy::Top);
        cx.notify();
    }

    pub fn step_highlight(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        let fallback = self
            .current_track_id
            .and_then(|id| self.row_data.iter().position(|r| r.base.id == id));
        let Some(next) = crate::track_spectrum::step_highlight_index(
            self.highlighted_ix,
            fallback,
            self.row_data.len(),
            delta,
        ) else {
            return false;
        };
        self.highlighted_ix = Some(next);
        if let Some(item_ix) = self
            .items
            .iter()
            .position(|item| matches!(item, Item::Track(ix) if *ix == next))
        {
            self.scroll_handle
                .scroll_to_item(item_ix, gpui::ScrollStrategy::Center);
        }
        let row = &self.row_data[next];
        let track = &self.tracks_all[row.track_all_ix];
        crate::track_spectrum::set_keyboard_highlight(
            cx.entity_id(),
            track,
            row.artist.clone(),
            cx,
        );
        cx.notify();
        true
    }

    pub fn play_highlighted(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(row) = self.highlighted_ix.and_then(|ix| self.row_data.get(ix)) else {
            return false;
        };
        let track_all_ix = row.track_all_ix;
        crate::track_list::play_replacing_queue(
            self.tracks_all.clone(),
            track_all_ix,
            self.source,
            window,
            cx,
        );
        true
    }

    pub fn clear_highlight(&mut self, cx: &mut Context<Self>) {
        if self.highlighted_ix.take().is_some() {
            cx.notify();
        }
    }

    fn recompute_visible(&mut self, cx: &mut Context<Self>) {
        let services = cx.global::<Services>();
        let mut cover_cache = services.cover_art_cache.borrow_mut();
        let library = &services.library;
        let show_unavailable = self.prefs.unavailable;
        if self.filter.is_empty() {
            self.row_data = self
                .tracks_all
                .iter()
                .enumerate()
                .filter(|(_, t)| show_unavailable || t.available)
                .map(|(ix, t)| {
                    CoverTrackRow::from_track(t, ix, &self.names, &mut cover_cache, library)
                })
                .collect();
        } else {
            let indices = fuzzy_sorted(
                &mut self.matcher,
                &self.filter,
                self.haystacks
                    .iter()
                    .enumerate()
                    .map(|(ix, h)| (ix, h.as_str())),
            );
            self.row_data = indices
                .into_iter()
                .filter(|&ix| show_unavailable || self.tracks_all[ix].available)
                .map(|ix| {
                    CoverTrackRow::from_track(
                        &self.tracks_all[ix],
                        ix,
                        &self.names,
                        &mut cover_cache,
                        library,
                    )
                })
                .collect();
        }
        let show_sort_header = self.source == QueueSource::AllTracks && !self.row_data.is_empty();
        let (items, sizes) = Self::build_items(self.row_data.len(), show_sort_header);
        self.items = items;
        self.item_sizes = Rc::new(sizes);
    }
}

impl Render for PlaylistTracksView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let border = Colors::border(cx);
        let list_hover = Colors::list_hover(cx);
        let muted = Colors::muted(cx);
        let muted_fg = Colors::muted_foreground(cx);
        let foreground = Colors::foreground(cx);
        let liked_enabled = cx.global::<SettingsStore>().liked_enabled();
        let playlists_enabled = cx.global::<SettingsStore>().playlists_enabled();
        let live = self.is_playing && self.current_track_id.is_some() && mini::available(cx);
        let hero_colors = HeroColors {
            foreground,
            muted_fg,
            placeholder_bg: Colors::secondary(cx),
            placeholder_fg: muted_fg,
        };

        if self.row_data.is_empty() {
            let message = if self.tracks_all.is_empty() {
                tr().playlist_is_empty.clone()
            } else if self.filter.is_empty() {
                self.unavailable
                    .clone()
                    .unwrap_or_else(|| tr().no_tracks_match.clone())
            } else {
                tr().no_tracks_match.clone()
            };
            return v_flex()
                .size_full()
                .pt(px(TOP_PADDING))
                .child(self.hero(live, hero_colors, cx))
                .child(div().px_4().pt_2().text_color(muted_fg).child(message));
        }

        let p = PlaylistTrackRowParams {
            source: self.source,
            editable: self.editable,
            border,
            list_hover,
            muted,
            muted_fg,
            foreground,
            primary: Colors::primary(cx),
            liked_enabled,
            playlists_enabled,
            prefs: self.prefs,
            buttons: RowButtonColors::from_cx(cx),
        };
        let item_sizes = self.item_sizes.clone();
        v_flex()
            .size_full()
            .relative()
            .child(
                v_virtual_list(
                    cx.entity().clone(),
                    "playlist_tracks_list",
                    item_sizes,
                    move |view, visible_range, _window, cx| {
                        visible_range
                            .map(|ix| match view.items[ix] {
                                Item::TopPadding => {
                                    div().w_full().h(px(TOP_PADDING)).into_any_element()
                                }
                                Item::Header => view.hero(live, hero_colors, cx),
                                Item::ColumnHeader => all_tracks_column_header(view, &p),
                                Item::Track(track_ix) => playlist_track_row(view, track_ix, &p, cx),
                            })
                            .collect::<Vec<_>>()
                    },
                )
                .track_scroll(&self.scroll_handle)
                .flex_1(),
            )
            .scrollbar(&self.scroll_handle, ScrollbarAxis::Vertical)
    }
}

fn playlist_cover_id(source: QueueSource, library: &LibraryService) -> Option<i64> {
    let QueueSource::Playlist(pid) = source else {
        return None;
    };
    library
        .playlists()
        .into_iter()
        .find(|p| p.id == pid)
        .and_then(|p| p.cover_art_id)
}

fn load_tracks(
    source: QueueSource,
    all_tracks_sort: (AllTracksSort, bool),
    library: &LibraryService,
) -> Vec<Rc<music_library::Track>> {
    let tracks = match source {
        QueueSource::AllTracks => library.all_tracks_sorted(all_tracks_sort.0, all_tracks_sort.1),
        QueueSource::Playlist(id) => library.tracks_for_playlist(id),
        QueueSource::Unknown => Vec::new(),
    };
    tracks.into_iter().map(Rc::new).collect()
}

struct PlaylistTrackRowParams {
    source: QueueSource,
    editable: bool,
    border: gpui::Hsla,
    list_hover: gpui::Hsla,
    muted: gpui::Hsla,
    muted_fg: gpui::Hsla,
    foreground: gpui::Hsla,
    primary: gpui::Hsla,
    liked_enabled: bool,
    playlists_enabled: bool,
    prefs: TrackListPrefs,
    buttons: RowButtonColors,
}

fn select_all_tracks_sort(clicked: AllTracksSort, cx: &mut gpui::App) {
    let (cur, cur_desc) = cx.global::<SettingsStore>().all_tracks_sort();
    let (next_sort, next_desc) = AllTracksSort::select(cur, cur_desc, clicked);
    if let Err(e) = cx
        .global_mut::<SettingsStore>()
        .set_all_tracks_sort(next_sort, next_desc)
    {
        crate::settings_store::notify_save_error(cx, e);
    }
}

fn sort_arrow_icon(desc: bool, color: gpui::Hsla) -> gpui::AnyElement {
    let path = if desc {
        "icons/sort-desc.svg"
    } else {
        "icons/sort-asc.svg"
    };
    svg()
        .path(path)
        .size(px(10.))
        .flex_shrink_0()
        .text_color(color)
        .into_any_element()
}

fn sort_column_button(
    id: &'static str,
    label: SharedString,
    sort: AllTracksSort,
    active_sort: (AllTracksSort, bool),
    right_aligned: bool,
    p: &PlaylistTrackRowParams,
) -> gpui::Stateful<gpui::Div> {
    let (current, desc) = active_sort;
    let active = current == sort;
    let text_color = if active { p.foreground } else { p.muted_fg };
    let hover_color = p.foreground;
    let tip = all_tracks_sort_label(sort);

    h_flex()
        .id(id)
        .h_full()
        .gap_1()
        .items_center()
        .when(right_aligned, |d| d.justify_end())
        .cursor_pointer()
        .text_xs()
        .text_color(text_color)
        .when(active, |d| d.font_weight(FontWeight::SEMIBOLD))
        .hover(move |s| s.text_color(hover_color))
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .on_click(move |_, _, cx| select_all_tracks_sort(sort, cx))
        .child(
            div()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(label),
        )
        .when(active, |d| d.child(sort_arrow_icon(desc, p.primary)))
}

fn is_sort_column_visible(sort: AllTracksSort, prefs: TrackListPrefs) -> bool {
    match sort {
        AllTracksSort::Title | AllTracksSort::Duration | AllTracksSort::TrackNumber => true,
        AllTracksSort::Artist => prefs.artist,
        AllTracksSort::Album => prefs.album,
        AllTracksSort::Year => prefs.year,
        AllTracksSort::DateAdded => false,
    }
}

fn all_tracks_column_header(
    view: &PlaylistTracksView,
    p: &PlaylistTrackRowParams,
) -> gpui::AnyElement {
    let active_sort = view.all_tracks_sort;
    let (current, desc) = active_sort;
    let vm = view_menu_strings();
    let tm = track_menu_strings();
    let show_extra_pill = !is_sort_column_visible(current, p.prefs);

    let row_el = h_flex()
        .id("all-tracks-sort-header")
        .w_full()
        .h(px(COLUMN_HEADER_HEIGHT))
        .pl_4()
        .pr_2()
        .gap_2()
        .items_center()
        .border_b(px(1.))
        .border_color(p.border)
        .child(
            sort_column_button(
                "all-tracks-col-track-num",
                SharedString::new_static("#"),
                AllTracksSort::TrackNumber,
                active_sort,
                false,
                p,
            )
            .w(px(COVER_SIZE))
            .flex_shrink_0()
            .justify_center(),
        )
        .child(
            sort_column_button(
                "all-tracks-col-title",
                vm.title.clone(),
                AllTracksSort::Title,
                active_sort,
                false,
                p,
            )
            .flex_1()
            .flex_grow(TITLE_SHARE)
            .min_w(rems(TITLE_MIN_WIDTH)),
        )
        .when(p.prefs.artist, |row| {
            row.child(
                sort_column_button(
                    "all-tracks-col-artist",
                    vm.artist.clone(),
                    AllTracksSort::Artist,
                    active_sort,
                    false,
                    p,
                )
                .flex_basis(px(0.))
                .flex_grow(NAME_SHARE)
                .min_w(px(0.)),
            )
        })
        .when(p.prefs.album, |row| {
            row.child(
                sort_column_button(
                    "all-tracks-col-album",
                    vm.album.clone(),
                    AllTracksSort::Album,
                    active_sort,
                    false,
                    p,
                )
                .flex_basis(px(0.))
                .flex_grow(NAME_SHARE)
                .min_w(px(0.)),
            )
        })
        .when(p.prefs.year, |row| {
            row.child(
                sort_column_button(
                    "all-tracks-col-year",
                    vm.year.clone(),
                    AllTracksSort::Year,
                    active_sort,
                    true,
                    p,
                )
                .w(rems(YEAR_COLUMN_WIDTH))
                .flex_shrink_0(),
            )
        })
        .when(show_extra_pill, |row| {
            let label = all_tracks_sort_label(current);
            let hover_bg = p.list_hover;
            row.child(
                h_flex()
                    .id("all-tracks-col-active-extra")
                    .flex_shrink_0()
                    .h(px(22.))
                    .px_2()
                    .gap_1()
                    .items_center()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(p.border)
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.foreground)
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_bg))
                    .on_click(move |_, _, cx| select_all_tracks_sort(current, cx))
                    .child(label)
                    .child(sort_arrow_icon(desc, p.primary)),
            )
        })
        .when(!show_extra_pill && p.playlists_enabled, |row| {
            row.child(div().w(rems(26. / 16.)).flex_shrink_0())
        })
        .when(!show_extra_pill && p.liked_enabled, |row| {
            row.child(div().w(rems(26. / 16.)).flex_shrink_0())
        })
        .child(
            sort_column_button(
                "all-tracks-col-duration",
                tm.duration.clone(),
                AllTracksSort::Duration,
                active_sort,
                true,
                p,
            )
            .min_w(rems(2.5))
            .flex_shrink_0(),
        )
        .child(div().w(rems(26. / 16.)).flex_shrink_0());

    row_el
        .context_menu(|popup, _, cx| build_all_tracks_sort_menu(popup, cx))
        .into_any_element()
}

fn playlist_track_row(
    view: &mut PlaylistTracksView,
    track_ix: usize,
    p: &PlaylistTrackRowParams,
    cx: &mut Context<PlaylistTracksView>,
) -> gpui::AnyElement {
    let row = &view.row_data[track_ix];
    let track_id = row.base.id;
    let track_all_ix = row.track_all_ix;
    let is_current = Some(track_id) == view.current_track_id;
    let is_highlighted = view.highlighted_ix == Some(track_ix);
    let available = row.base.available;
    let is_playing = view.is_playing;
    let track_for_queue = view.tracks_all[row.track_all_ix].clone();
    let track_for_hover = track_for_queue.clone();
    let artist_for_hover = row.artist.clone();
    let list_id = cx.entity_id();
    let remove_playlist_id = match p.source {
        QueueSource::Playlist(id) if p.editable => Some(id),
        _ => None,
    };
    let can_reorder = remove_playlist_id.is_some() && view.filter.is_empty();
    let drag_title = row.base.title.clone();
    let menu = TrackMenu {
        track: track_for_queue.clone(),
        liked: row.base.liked,
        place: match p.source {
            QueueSource::AllTracks => MenuPlace::AllTracks,
            _ => remove_playlist_id.map_or(
                MenuPlace::Library {
                    album_page: false,
                    page_artist: None,
                },
                MenuPlace::Playlist,
            ),
        },
        play: view_action(cx.weak_entity(), move |this, window, cx| {
            crate::track_list::play_replacing_queue(
                this.tracks_all.clone(),
                track_all_ix,
                this.source,
                window,
                cx,
            );
        }),
        remove_from_queue: None,
    };

    let cover_el = cover_thumb(row.cover.as_ref(), COVER_SIZE, 3., p.muted, p.muted_fg);

    let leading: gpui::AnyElement = if is_current {
        let icon = if is_playing {
            "icons/play.svg"
        } else {
            "icons/pause.svg"
        };
        div()
            .size(px(COVER_SIZE))
            .flex()
            .items_center()
            .justify_center()
            .child(svg().path(icon).size(px(12.)).text_color(p.foreground))
            .into_any_element()
    } else {
        cover_el
    };

    let current_title_color = is_current
        .then(|| crate::track_list::current_title_color(cx))
        .flatten();
    let row_el = h_flex()
        .group(LIKE_ROW_GROUP)
        .w_full()
        .h(px(TRACK_ROW_HEIGHT))
        .pl_4()
        .pr_2()
        .gap_2()
        .items_center()
        .border_b(px(1.))
        .border_color(p.border)
        .when(is_current, |s| crate::track_list::current_row(s, cx))
        .when(is_highlighted, |s| {
            crate::track_list::highlighted_row(s, is_current, cx)
        })
        .when(!available, |s| s.opacity(0.45))
        .when(current_title_color.is_none(), |s| {
            s.hover(|s| s.bg(p.list_hover))
        })
        .child(leading)
        .child(
            div()
                .flex_1()
                .flex_grow(TITLE_SHARE)
                .min_w(rems(TITLE_MIN_WIDTH))
                .overflow_hidden()
                .text_ellipsis()
                .text_sm()
                .when(is_current, |d| d.font_weight(FontWeight::SEMIBOLD))
                .when_some(current_title_color, |d, color| d.text_color(color))
                .child(row.base.title.clone()),
        );
    let row_el = track_columns(row_el, row, p.prefs, p.muted_fg)
        .when(p.playlists_enabled, |el| {
            el.child(add_to_playlist_button(track_id, &p.buttons))
        })
        .when(p.liked_enabled, |el| {
            el.child(like_button(track_id, row.base.liked, &p.buttons))
        })
        .when_some(remove_playlist_id, |el, pid| {
            el.child(remove_from_playlist_button(track_id, pid, &p.buttons))
        })
        .child(track_duration(cx, row.base.duration.clone()))
        .child(add_to_queue_button(track_for_queue, 26., 16., &p.buttons))
        .id(ElementId::Integer(track_id as u64))
        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
            if *hovered && this.highlighted_ix.take().is_some() {
                cx.notify();
            }
            crate::track_spectrum::on_row_hover(
                *hovered,
                list_id,
                &track_for_hover,
                artist_for_hover.clone(),
                cx,
            );
        }))
        .on_click(cx.listener(move |this, _, window, cx| {
            crate::track_list::play_replacing_queue(
                this.tracks_all.clone(),
                track_all_ix,
                this.source,
                window,
                cx,
            );
        }))
        .when(can_reorder, |row| {
            row.on_drag(
                DraggedPlaylistTrack {
                    from_pos: track_all_ix,
                    title: drag_title,
                },
                |drag, _, _, cx| {
                    cx.stop_propagation();
                    cx.new(|_| drag.clone())
                },
            )
            .drag_over::<DraggedPlaylistTrack>(move |style, drag, _, cx| {
                let style = if drag.from_pos < track_all_ix {
                    style.border_b_2()
                } else {
                    style.border_t_2().border_b(px(0.))
                };
                style.border_color(Colors::drag_border(cx))
            })
            .on_drop(
                cx.listener(move |_this, drag: &DraggedPlaylistTrack, _, cx| {
                    if drag.from_pos == track_all_ix {
                        return;
                    }
                    let Some(pid) = remove_playlist_id else {
                        return;
                    };
                    cx.global::<Services>().library.move_track_in_playlist(
                        pid,
                        drag.from_pos,
                        track_all_ix,
                    );
                }),
            )
        });
    track_context_menu(row_el, menu).into_any_element()
}
