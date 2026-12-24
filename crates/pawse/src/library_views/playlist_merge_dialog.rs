use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    Anchor, AnyElement, App, AppContext, Context, ElementId, Entity, FontWeight, Hsla,
    InteractiveElement, IntoElement, ParentElement, Pixels, Render, SharedString, Size,
    StatefulInteractiveElement, Styled, Subscription, Window, div, px, size, svg,
};
use gpui_component::{
    Disableable, Icon, Sizable, VirtualListScrollHandle, WindowExt,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    dialog::{Cancel, Confirm, DialogFooter},
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu, PopupMenuItem},
    notification::Notification,
    scroll::{ScrollableElement, ScrollbarAxis},
    v_flex, v_virtual_list,
};
use music_library::PlaylistSummary;
use ui_resources::i18n::playlist_features_strings;

use crate::library_service::LibraryService;
use crate::library_views::playlist_hero::fmt_total;
use crate::localization::tr;
use crate::services::Services;
use crate::theme_colors::Colors;
use crate::track_list::fmt_duration;
use app_core::playlist_merge::{
    LosslessFilter, MergeEvaluation, MergeFacets, MergeFilter, MergeOrder, MergeSetMode,
    MergeTrackMeta, TrackOrigin, compute_facets, evaluate_merge, extract_format,
    parse_duration_secs, parse_year, source_kind_label, suggested_merge_name,
};

const DIALOG_WIDTH: f32 = 880.;
const BODY_HEIGHT: f32 = 430.;
const FILTER_PANE_WIDTH: f32 = 304.;
const PREVIEW_ROW_HEIGHT: f32 = 46.;
const INITIAL_CHIP_LIMIT: usize = 16;

fn load_playlist_meta(library: &LibraryService, playlist_id: i64) -> Vec<MergeTrackMeta> {
    let tracks = library.tracks_for_playlist(playlist_id);
    if tracks.is_empty() {
        return Vec::new();
    }
    let ids: Vec<i64> = tracks.iter().map(|t| t.id).collect();
    let artists_map = library.track_artists_map(&ids);
    let album_artists_map = library.track_album_artists_map(&ids);
    let albums_map = library.track_albums_map(&ids);
    let genres_map = library.track_genres_map(&ids);
    let source_kinds: HashMap<i64, String> = library
        .sources()
        .into_iter()
        .map(|s| (s.id, source_kind_label(&s.kind)))
        .collect();

    tracks
        .into_iter()
        .map(|track| {
            let id = track.id;
            let source_label = match track.remote() {
                Some(remote) => source_kinds
                    .get(&remote.source_id)
                    .cloned()
                    .unwrap_or_else(|| "Remote".to_string()),
                None => "Local".to_string(),
            };
            let format = extract_format(&track.path);
            MergeTrackMeta {
                artists: artists_map.get(&id).cloned().unwrap_or_default(),
                album_artists: album_artists_map.get(&id).cloned().unwrap_or_default(),
                album: albums_map.get(&id).cloned(),
                genres: genres_map.get(&id).cloned().unwrap_or_default(),
                source_label,
                format,
                track,
            }
        })
        .collect()
}

struct MergePlaylistsView {
    playlists: Vec<PlaylistSummary>,
    playlist_a_id: Option<i64>,
    playlist_b_id: Option<i64>,
    tracks_a: Vec<MergeTrackMeta>,
    tracks_b: Vec<MergeTrackMeta>,
    facets: MergeFacets,
    filter: MergeFilter,
    overrides: HashMap<i64, bool>,
    evaluation: MergeEvaluation,
    row_sizes: Rc<Vec<Size<Pixels>>>,
    preview_scroll: VirtualListScrollHandle,
    delete_originals: bool,
    name_touched: bool,
    show_all_artists: bool,
    show_all_albums: bool,
    name_input: Entity<InputState>,
    search_input: Entity<InputState>,
    min_year_input: Entity<InputState>,
    max_year_input: Entity<InputState>,
    min_dur_input: Entity<InputState>,
    max_dur_input: Entity<InputState>,
    _subs: Vec<Subscription>,
}

impl MergePlaylistsView {
    fn new(initial_a: Option<i64>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let library = cx.global::<Services>().library.clone();
        let playlists = library.playlists();

        let playlist_a_id = initial_a
            .filter(|id| playlists.iter().any(|p| p.id == *id))
            .or_else(|| playlists.first().map(|p| p.id));
        let playlist_b_id = playlists
            .iter()
            .find(|p| Some(p.id) != playlist_a_id)
            .map(|p| p.id);

        let initial_name = Self::compute_suggested_name(&playlists, playlist_a_id, playlist_b_id);

        let strings = playlist_features_strings();
        let name_input = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder(tr().playlist_name.clone());
            input.set_value(initial_name, window, cx);
            input
        });
        let search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(strings.merge_search_placeholder.clone())
        });
        let min_year_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(SharedString::new_static("Min")));
        let max_year_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(SharedString::new_static("Max")));
        let min_dur_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(SharedString::new_static("0:00")));
        let max_dur_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(SharedString::new_static("10:00")));

        let subs = vec![
            cx.subscribe_in(
                &name_input,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => {
                        this.name_touched = true;
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => {
                        window.dispatch_action(Box::new(Confirm { secondary: false }), cx);
                    }
                    _ => {}
                },
            ),
            cx.subscribe(&search_input, |this, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.filter.search = input.read(cx).value().to_string();
                    this.recompute(cx);
                }
            }),
            cx.subscribe(&min_year_input, |this, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.filter.min_year = parse_year(input.read(cx).value().as_ref());
                    this.recompute(cx);
                }
            }),
            cx.subscribe(&max_year_input, |this, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.filter.max_year = parse_year(input.read(cx).value().as_ref());
                    this.recompute(cx);
                }
            }),
            cx.subscribe(&min_dur_input, |this, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.filter.min_duration_secs =
                        parse_duration_secs(input.read(cx).value().as_ref());
                    this.recompute(cx);
                }
            }),
            cx.subscribe(&max_dur_input, |this, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.filter.max_duration_secs =
                        parse_duration_secs(input.read(cx).value().as_ref());
                    this.recompute(cx);
                }
            }),
        ];

        let mut view = Self {
            playlists,
            playlist_a_id,
            playlist_b_id,
            tracks_a: Vec::new(),
            tracks_b: Vec::new(),
            facets: MergeFacets::default(),
            filter: MergeFilter::default(),
            overrides: HashMap::new(),
            evaluation: MergeEvaluation::default(),
            row_sizes: Rc::new(Vec::new()),
            preview_scroll: VirtualListScrollHandle::new(),
            delete_originals: false,
            name_touched: false,
            show_all_artists: false,
            show_all_albums: false,
            name_input,
            search_input,
            min_year_input,
            max_year_input,
            min_dur_input,
            max_dur_input,
            _subs: subs,
        };
        view.reload_sources(cx);
        view
    }

    fn compute_suggested_name(
        playlists: &[PlaylistSummary],
        a_id: Option<i64>,
        b_id: Option<i64>,
    ) -> String {
        let name_a = a_id
            .and_then(|id| playlists.iter().find(|p| p.id == id))
            .map(|p| p.name.as_str())
            .unwrap_or("");
        let name_b = b_id
            .and_then(|id| playlists.iter().find(|p| p.id == id))
            .map(|p| p.name.as_str())
            .unwrap_or("");
        suggested_merge_name(name_a, name_b)
    }

    fn playlist_by_id(&self, id: Option<i64>) -> Option<&PlaylistSummary> {
        id.and_then(|target| self.playlists.iter().find(|p| p.id == target))
    }

    fn has_distinct_sources(&self) -> bool {
        matches!((self.playlist_a_id, self.playlist_b_id), (Some(a), Some(b)) if a != b)
    }

    fn has_file_backed_source(&self) -> bool {
        self.playlist_by_id(self.playlist_a_id)
            .is_some_and(|p| p.file_path.is_some())
            || self
                .playlist_by_id(self.playlist_b_id)
                .is_some_and(|p| p.file_path.is_some())
    }

    fn can_create(&self, cx: &App) -> bool {
        self.has_distinct_sources()
            && self.evaluation.selected_count > 0
            && !self.name_input.read(cx).value().trim().is_empty()
    }

    fn sync_suggested_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.name_touched {
            return;
        }
        let suggested =
            Self::compute_suggested_name(&self.playlists, self.playlist_a_id, self.playlist_b_id);
        self.name_input.update(cx, |input, cx| {
            input.set_value(suggested, window, cx);
        });
        self.name_touched = false;
    }

    fn select_playlist_a(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if self.playlist_a_id == Some(id) {
            return;
        }
        if self.playlist_b_id == Some(id) {
            self.playlist_b_id = self.playlist_a_id;
        }
        self.playlist_a_id = Some(id);
        self.sync_suggested_name(window, cx);
        self.reload_sources(cx);
    }

    fn select_playlist_b(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if self.playlist_b_id == Some(id) {
            return;
        }
        if self.playlist_a_id == Some(id) {
            self.playlist_a_id = self.playlist_b_id;
        }
        self.playlist_b_id = Some(id);
        self.sync_suggested_name(window, cx);
        self.reload_sources(cx);
    }

    fn swap_playlists(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        std::mem::swap(&mut self.playlist_a_id, &mut self.playlist_b_id);
        self.sync_suggested_name(window, cx);
        self.reload_sources(cx);
    }

    fn reload_sources(&mut self, cx: &mut Context<Self>) {
        let library = cx.global::<Services>().library.clone();
        self.tracks_a = self
            .playlist_a_id
            .map(|id| load_playlist_meta(&library, id))
            .unwrap_or_default();
        self.tracks_b = self
            .playlist_b_id
            .map(|id| load_playlist_meta(&library, id))
            .unwrap_or_default();
        self.facets = compute_facets(&self.tracks_a, &self.tracks_b);

        // Prune facet filter selections that no longer exist in the newly picked playlists.
        let valid_genres: HashSet<&str> =
            self.facets.genres.iter().map(|(k, _)| k.as_str()).collect();
        self.filter
            .genres
            .retain(|k| valid_genres.contains(k.as_str()));
        let valid_artists: HashSet<&str> = self
            .facets
            .artists
            .iter()
            .map(|(k, _)| k.as_str())
            .collect();
        self.filter
            .artists
            .retain(|k| valid_artists.contains(k.as_str()));
        let valid_albums: HashSet<&str> =
            self.facets.albums.iter().map(|(k, _)| k.as_str()).collect();
        self.filter
            .albums
            .retain(|k| valid_albums.contains(k.as_str()));
        let valid_sources: HashSet<&str> = self
            .facets
            .sources
            .iter()
            .map(|(k, _)| k.as_str())
            .collect();
        self.filter
            .sources
            .retain(|k| valid_sources.contains(k.as_str()));
        let valid_formats: HashSet<&str> = self
            .facets
            .formats
            .iter()
            .map(|(k, _)| k.as_str())
            .collect();
        self.filter
            .formats
            .retain(|k| valid_formats.contains(k.as_str()));

        self.overrides.clear();
        self.show_all_artists = false;
        self.show_all_albums = false;
        self.recompute(cx);
    }

    fn recompute(&mut self, cx: &mut Context<Self>) {
        self.evaluation = evaluate_merge(
            &self.tracks_a,
            &self.tracks_b,
            &self.filter,
            &self.overrides,
        );
        self.row_sizes = Rc::new(vec![
            size(px(0.), px(PREVIEW_ROW_HEIGHT));
            self.evaluation.visible.len()
        ]);
        cx.notify();
    }

    fn reset_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter = MergeFilter::default();
        self.overrides.clear();
        for input in [
            &self.search_input,
            &self.min_year_input,
            &self.max_year_input,
            &self.min_dur_input,
            &self.max_dur_input,
        ] {
            input.update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.recompute(cx);
    }

    fn toggle_track(&mut self, track_id: i64, cx: &mut Context<Self>) {
        let current = self.overrides.get(&track_id).copied().unwrap_or(true);
        self.overrides.insert(track_id, !current);
        self.recompute(cx);
    }

    fn select_all_visible(&mut self, included: bool, cx: &mut Context<Self>) {
        for entry in &self.evaluation.visible {
            if included {
                self.overrides.remove(&entry.candidate.meta.track.id);
            } else {
                self.overrides.insert(entry.candidate.meta.track.id, false);
            }
        }
        self.recompute(cx);
    }

    fn toggle_facet(set: &mut HashSet<String>, value: String) {
        if !set.remove(&value) {
            set.insert(value);
        }
    }

    fn commit(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.can_create(cx) {
            return false;
        }
        let name = self.name_input.read(cx).value().trim().to_string();
        let track_ids = self.evaluation.selected_track_ids();
        if name.is_empty() || track_ids.is_empty() {
            return false;
        }
        let delete_ids: Vec<i64> = if self.delete_originals {
            [self.playlist_a_id, self.playlist_b_id]
                .into_iter()
                .flatten()
                .collect()
        } else {
            Vec::new()
        };
        let library = cx.global::<Services>().library.clone();
        let count = track_ids.len();
        if library
            .create_merged_playlist(&name, &track_ids, &delete_ids)
            .is_some()
        {
            let strings = playlist_features_strings();
            window.push_notification(
                Notification::success(strings.merge_created_message(&name, count))
                    .title(strings.merge_dialog_title.clone()),
                cx,
            );
            true
        } else {
            false
        }
    }

    fn render_playlist_dropdown(
        &self,
        id: &'static str,
        selected_id: Option<i64>,
        other_id: Option<i64>,
        is_a: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label: SharedString = match self.playlist_by_id(selected_id) {
            Some(p) => format!("{} ({})", p.name, p.track_count).into(),
            None => "Select playlist…".into(),
        };
        let playlists = self.playlists.clone();
        let entity = cx.entity().clone();
        Button::new(id)
            .small()
            .w_full()
            .label(label)
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _, _| {
                playlists
                    .iter()
                    .fold(menu.max_h(px(280.)).scrollable(true), |menu, playlist| {
                        let pid = playlist.id;
                        let checked = selected_id == Some(pid);
                        let is_other = other_id == Some(pid);
                        let item_label: SharedString = if is_other {
                            format!("{} ({}) · swap", playlist.name, playlist.track_count).into()
                        } else {
                            format!("{} ({})", playlist.name, playlist.track_count).into()
                        };
                        let entity = entity.clone();
                        menu.item(PopupMenuItem::new(item_label).checked(checked).on_click(
                            move |_, window, cx| {
                                entity.update(cx, |this, cx| {
                                    if is_a {
                                        this.select_playlist_a(pid, window, cx);
                                    } else {
                                        this.select_playlist_b(pid, window, cx);
                                    }
                                });
                            },
                        ))
                    })
            })
            .into_any_element()
    }

    fn render_order_dropdown(&self, cx: &mut Context<Self>) -> AnyElement {
        let current = self.filter.order;
        let entity = cx.entity().clone();
        Button::new("merge-order-dropdown")
            .small()
            .flex_1()
            .label(SharedString::new_static(current.label()))
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _, _| {
                MergeOrder::ALL.into_iter().fold(
                    menu.max_h(px(280.)).scrollable(true),
                    |menu, order| {
                        let entity = entity.clone();
                        menu.item(
                            PopupMenuItem::new(SharedString::new_static(order.label()))
                                .checked(order == current)
                                .on_click(move |_, _, cx| {
                                    entity.update(cx, |this, cx| {
                                        this.filter.order = order;
                                        this.recompute(cx);
                                    });
                                }),
                        )
                    },
                )
            })
            .into_any_element()
    }
}

#[derive(Clone, Copy)]
struct ChipPalette {
    primary: Hsla,
    primary_fg: Hsla,
    idle_bg: Hsla,
    hover_bg: Hsla,
    fg: Hsla,
    border: Hsla,
}

fn filter_chip(
    id: impl Into<ElementId>,
    label: SharedString,
    selected: bool,
    palette: ChipPalette,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let base = div()
        .id(id)
        .px_2()
        .py(px(3.))
        .rounded(px(6.))
        .border_1()
        .text_xs()
        .cursor_pointer()
        .on_click(move |_, window, cx| on_click(window, cx))
        .child(label);
    if selected {
        base.bg(palette.primary)
            .border_color(palette.primary)
            .text_color(palette.primary_fg)
            .into_any_element()
    } else {
        base.bg(palette.idle_bg)
            .border_color(palette.border)
            .text_color(palette.fg)
            .hover(move |s| s.bg(palette.hover_bg))
            .into_any_element()
    }
}

fn section_header(
    title: impl Into<SharedString>,
    muted_fg: Hsla,
    trailing: Option<AnyElement>,
) -> AnyElement {
    h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(muted_fg)
                .child(title.into()),
        )
        .children(trailing)
        .into_any_element()
}

type ExpandCallback = Box<dyn Fn(&mut App) + 'static>;

struct FacetGroupSpec<'a> {
    id_prefix: &'static str,
    title: &'static str,
    items: &'a [(String, usize)],
    selected: &'a HashSet<String>,
    expanded: bool,
    palette: ChipPalette,
    muted_fg: Hsla,
}

fn render_facet_group(
    spec: FacetGroupSpec<'_>,
    on_toggle: impl Fn(String, &mut App) + Clone + 'static,
    on_clear: impl Fn(&mut App) + 'static,
    on_expand: Option<ExpandCallback>,
) -> Option<AnyElement> {
    if spec.items.is_empty() {
        return None;
    }
    let id_prefix = spec.id_prefix;
    let has_selection = !spec.selected.is_empty();
    let clear_btn = has_selection.then(|| {
        div()
            .id((id_prefix, 999_999usize))
            .text_xs()
            .text_color(spec.palette.primary)
            .cursor_pointer()
            .on_click(move |_, _, cx| on_clear(cx))
            .child("All")
            .into_any_element()
    });
    let limit = if spec.expanded {
        spec.items.len()
    } else {
        INITIAL_CHIP_LIMIT
    };
    let mut chips = h_flex().flex_wrap().gap_1();
    for (ix, (name, count)) in spec.items.iter().take(limit).enumerate() {
        let active = spec.selected.contains(name);
        let value = name.clone();
        let on_toggle = on_toggle.clone();
        chips = chips.child(filter_chip(
            (id_prefix, ix),
            format!("{name} ({count})").into(),
            active,
            spec.palette,
            move |_, cx| on_toggle(value.clone(), cx),
        ));
    }
    let hidden_count = spec.items.len().saturating_sub(limit);
    let expand_row = if hidden_count > 0 {
        on_expand.map(|cb| {
            div()
                .id((id_prefix, 999_998usize))
                .text_xs()
                .text_color(spec.palette.primary)
                .cursor_pointer()
                .on_click(move |_, _, cx| cb(cx))
                .child(format!("Show {hidden_count} more…"))
                .into_any_element()
        })
    } else {
        None
    };

    Some(
        v_flex()
            .gap_1p5()
            .child(section_header(spec.title, spec.muted_fg, clear_btn))
            .child(chips)
            .children(expand_row)
            .into_any_element(),
    )
}

impl Render for MergePlaylistsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let strings = playlist_features_strings();
        let fg = Colors::foreground(cx);
        let muted_fg = Colors::muted_foreground(cx);
        let border = Colors::border(cx);
        let surface = Colors::group_box(cx);
        let list_hover = Colors::list_hover(cx);
        let primary = Colors::primary(cx);
        let primary_fg = Colors::primary_foreground(cx);
        let danger = Colors::danger(cx);
        let chip_palette = ChipPalette {
            primary,
            primary_fg,
            idle_bg: Colors::secondary(cx),
            hover_bg: Colors::muted(cx),
            fg,
            border,
        };

        if self.playlists.len() < 2 {
            return v_flex()
                .p_4()
                .gap_2()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_sm()
                        .text_color(muted_fg)
                        .child(strings.merge_need_two_playlists.clone()),
                )
                .into_any_element();
        }

        // Top section: Source A, Swap, Source B, Destination Name, Lifecycle mode
        let source_row = h_flex()
            .w_full()
            .gap_2()
            .items_end()
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(muted_fg)
                            .child(strings.merge_playlist_a.clone()),
                    )
                    .child(self.render_playlist_dropdown(
                        "merge-playlist-a",
                        self.playlist_a_id,
                        self.playlist_b_id,
                        true,
                        cx,
                    )),
            )
            .child(
                Button::new("merge-swap")
                    .small()
                    .ghost()
                    .icon(Icon::default().path("icons/swap.svg"))
                    .tooltip(strings.merge_swap_tooltip.clone())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.swap_playlists(window, cx);
                    })),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(muted_fg)
                            .child(strings.merge_playlist_b.clone()),
                    )
                    .child(self.render_playlist_dropdown(
                        "merge-playlist-b",
                        self.playlist_b_id,
                        self.playlist_a_id,
                        false,
                        cx,
                    )),
            );

        let keep_selected = !self.delete_originals;
        let entity_keep = cx.entity().clone();
        let entity_delete = cx.entity().clone();
        let destination_row = h_flex()
            .w_full()
            .gap_3()
            .items_end()
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(muted_fg)
                            .child(strings.merge_new_name.clone()),
                    )
                    .child(Input::new(&self.name_input).small()),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(muted_fg)
                            .child(strings.merge_after_creating.clone()),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .child(filter_chip(
                                "merge-mode-keep",
                                strings.merge_keep_originals.clone(),
                                keep_selected,
                                chip_palette,
                                move |_, cx| {
                                    entity_keep.update(cx, |this, cx| {
                                        this.delete_originals = false;
                                        cx.notify();
                                    });
                                },
                            ))
                            .child(filter_chip(
                                "merge-mode-delete",
                                strings.merge_delete_originals.clone(),
                                self.delete_originals,
                                ChipPalette {
                                    primary: danger,
                                    ..chip_palette
                                },
                                move |_, cx| {
                                    entity_delete.update(cx, |this, cx| {
                                        this.delete_originals = true;
                                        cx.notify();
                                    });
                                },
                            )),
                    ),
            );

        let delete_warning = self.delete_originals.then(|| {
            let text = if self.has_file_backed_source() {
                strings.merge_delete_warning_file.clone()
            } else {
                strings.merge_delete_warning.clone()
            };
            h_flex()
                .gap_1p5()
                .items_center()
                .px_2p5()
                .py_1()
                .rounded(px(6.))
                .bg(danger.opacity(0.12))
                .border_1()
                .border_color(danger.opacity(0.35))
                .child(
                    svg()
                        .path("icons/triangle-alert.svg")
                        .size(px(13.))
                        .flex_shrink_0()
                        .text_color(danger),
                )
                .child(div().text_xs().text_color(fg).child(text))
        });

        // Left pane: Filters
        let mut set_mode_chips = h_flex().flex_wrap().gap_1();
        for (ix, mode) in MergeSetMode::ALL.into_iter().enumerate() {
            let entity = cx.entity().clone();
            set_mode_chips = set_mode_chips.child(filter_chip(
                ("merge-set-mode", ix),
                SharedString::new_static(mode.label()),
                self.filter.set_mode == mode,
                chip_palette,
                move |_, cx| {
                    entity.update(cx, |this, cx| {
                        this.filter.set_mode = mode;
                        this.recompute(cx);
                    });
                },
            ));
        }

        let mut lossless_chips = h_flex().flex_wrap().gap_1();
        for (ix, mode) in LosslessFilter::ALL.into_iter().enumerate() {
            let entity = cx.entity().clone();
            lossless_chips = lossless_chips.child(filter_chip(
                ("merge-lossless", ix),
                SharedString::new_static(mode.label()),
                self.filter.lossless == mode,
                chip_palette,
                move |_, cx| {
                    entity.update(cx, |this, cx| {
                        this.filter.lossless = mode;
                        this.recompute(cx);
                    });
                },
            ));
        }

        let entity_a = cx.entity().clone();
        let entity_b = cx.entity().clone();
        let entity_dedup = cx.entity().clone();
        let entity_liked = cx.entity().clone();
        let entity_avail = cx.entity().clone();
        let origin_and_flags = h_flex()
            .flex_wrap()
            .gap_1()
            .child(filter_chip(
                "merge-inc-a",
                "Include A".into(),
                self.filter.include_a,
                chip_palette,
                move |_, cx| {
                    entity_a.update(cx, |this, cx| {
                        this.filter.include_a = !this.filter.include_a;
                        this.recompute(cx);
                    });
                },
            ))
            .child(filter_chip(
                "merge-inc-b",
                "Include B".into(),
                self.filter.include_b,
                chip_palette,
                move |_, cx| {
                    entity_b.update(cx, |this, cx| {
                        this.filter.include_b = !this.filter.include_b;
                        this.recompute(cx);
                    });
                },
            ))
            .child(filter_chip(
                "merge-dedup",
                "Deduplicate".into(),
                self.filter.deduplicate,
                chip_palette,
                move |_, cx| {
                    entity_dedup.update(cx, |this, cx| {
                        this.filter.deduplicate = !this.filter.deduplicate;
                        this.recompute(cx);
                    });
                },
            ))
            .child(filter_chip(
                "merge-liked",
                "Liked only".into(),
                self.filter.liked_only,
                chip_palette,
                move |_, cx| {
                    entity_liked.update(cx, |this, cx| {
                        this.filter.liked_only = !this.filter.liked_only;
                        this.recompute(cx);
                    });
                },
            ))
            .when(self.facets.has_unavailable, |row| {
                row.child(filter_chip(
                    "merge-avail",
                    "Available only".into(),
                    self.filter.available_only,
                    chip_palette,
                    move |_, cx| {
                        entity_avail.update(cx, |this, cx| {
                            this.filter.available_only = !this.filter.available_only;
                            this.recompute(cx);
                        });
                    },
                ))
            });

        let order_row = h_flex()
            .gap_1()
            .items_center()
            .child(self.render_order_dropdown(cx))
            .when(self.filter.order == MergeOrder::Shuffle, |row| {
                row.child(
                    Button::new("merge-reshuffle")
                        .small()
                        .ghost()
                        .icon(Icon::default().path("icons/shuffle.svg"))
                        .tooltip(SharedString::new_static("Reshuffle order"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.filter.shuffle_seed = this
                                .filter
                                .shuffle_seed
                                .wrapping_mul(6364136223846793005)
                                .wrapping_add(1);
                            this.recompute(cx);
                        })),
                )
            });

        let entity_g = cx.entity().clone();
        let entity_g_clr = cx.entity().clone();
        let genres_section = render_facet_group(
            FacetGroupSpec {
                id_prefix: "merge-genre",
                title: "GENRE",
                items: &self.facets.genres,
                selected: &self.filter.genres,
                expanded: true,
                palette: chip_palette,
                muted_fg,
            },
            move |val, cx| {
                entity_g.update(cx, |this, cx| {
                    Self::toggle_facet(&mut this.filter.genres, val);
                    this.recompute(cx);
                });
            },
            move |cx| {
                entity_g_clr.update(cx, |this, cx| {
                    this.filter.genres.clear();
                    this.recompute(cx);
                });
            },
            None,
        );

        let entity_ar = cx.entity().clone();
        let entity_ar_clr = cx.entity().clone();
        let entity_ar_exp = cx.entity().clone();
        let artists_section = render_facet_group(
            FacetGroupSpec {
                id_prefix: "merge-artist",
                title: "ARTIST",
                items: &self.facets.artists,
                selected: &self.filter.artists,
                expanded: self.show_all_artists,
                palette: chip_palette,
                muted_fg,
            },
            move |val, cx| {
                entity_ar.update(cx, |this, cx| {
                    Self::toggle_facet(&mut this.filter.artists, val);
                    this.recompute(cx);
                });
            },
            move |cx| {
                entity_ar_clr.update(cx, |this, cx| {
                    this.filter.artists.clear();
                    this.recompute(cx);
                });
            },
            Some(Box::new(move |cx| {
                entity_ar_exp.update(cx, |this, cx| {
                    this.show_all_artists = true;
                    cx.notify();
                });
            })),
        );

        let entity_al = cx.entity().clone();
        let entity_al_clr = cx.entity().clone();
        let entity_al_exp = cx.entity().clone();
        let albums_section = render_facet_group(
            FacetGroupSpec {
                id_prefix: "merge-album",
                title: "ALBUM",
                items: &self.facets.albums,
                selected: &self.filter.albums,
                expanded: self.show_all_albums,
                palette: chip_palette,
                muted_fg,
            },
            move |val, cx| {
                entity_al.update(cx, |this, cx| {
                    Self::toggle_facet(&mut this.filter.albums, val);
                    this.recompute(cx);
                });
            },
            move |cx| {
                entity_al_clr.update(cx, |this, cx| {
                    this.filter.albums.clear();
                    this.recompute(cx);
                });
            },
            Some(Box::new(move |cx| {
                entity_al_exp.update(cx, |this, cx| {
                    this.show_all_albums = true;
                    cx.notify();
                });
            })),
        );

        let entity_src = cx.entity().clone();
        let entity_src_clr = cx.entity().clone();
        let sources_section = render_facet_group(
            FacetGroupSpec {
                id_prefix: "merge-source",
                title: "SOURCE",
                items: &self.facets.sources,
                selected: &self.filter.sources,
                expanded: true,
                palette: chip_palette,
                muted_fg,
            },
            move |val, cx| {
                entity_src.update(cx, |this, cx| {
                    Self::toggle_facet(&mut this.filter.sources, val);
                    this.recompute(cx);
                });
            },
            move |cx| {
                entity_src_clr.update(cx, |this, cx| {
                    this.filter.sources.clear();
                    this.recompute(cx);
                });
            },
            None,
        );

        let entity_fmt = cx.entity().clone();
        let entity_fmt_clr = cx.entity().clone();
        let formats_section = render_facet_group(
            FacetGroupSpec {
                id_prefix: "merge-format",
                title: "FORMAT",
                items: &self.facets.formats,
                selected: &self.filter.formats,
                expanded: true,
                palette: chip_palette,
                muted_fg,
            },
            move |val, cx| {
                entity_fmt.update(cx, |this, cx| {
                    Self::toggle_facet(&mut this.filter.formats, val);
                    this.recompute(cx);
                });
            },
            move |cx| {
                entity_fmt_clr.update(cx, |this, cx| {
                    this.filter.formats.clear();
                    this.recompute(cx);
                });
            },
            None,
        );

        let reset_visible = self.filter.has_active_filters() || !self.overrides.is_empty();
        let filter_pane = v_flex()
            .id("merge-filter-pane")
            .w(px(FILTER_PANE_WIDTH))
            .flex_shrink_0()
            .h_full()
            .overflow_y_scroll()
            .p_3()
            .gap_3()
            .rounded(px(8.))
            .bg(surface)
            .border_1()
            .border_color(border)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(fg)
                            .child(strings.merge_filters_heading.clone()),
                    )
                    .when(reset_visible, |row| {
                        row.child(
                            Button::new("merge-reset-filters")
                                .xsmall()
                                .ghost()
                                .label(strings.merge_reset_filters.clone())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.reset_filters(window, cx);
                                })),
                        )
                    }),
            )
            .child(
                v_flex()
                    .gap_1p5()
                    .child(section_header("COMBINE MODE", muted_fg, None))
                    .child(set_mode_chips),
            )
            .child(
                v_flex()
                    .gap_1p5()
                    .child(section_header("OPTIONS", muted_fg, None))
                    .child(origin_and_flags),
            )
            .child(
                v_flex()
                    .gap_1p5()
                    .child(section_header("SEARCH", muted_fg, None))
                    .child(Input::new(&self.search_input).small()),
            )
            .child(
                v_flex()
                    .gap_1p5()
                    .child(section_header("TRACK ORDER", muted_fg, None))
                    .child(order_row),
            )
            .child(
                v_flex()
                    .gap_1p5()
                    .child(section_header("YEAR RANGE", muted_fg, None))
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.min_year_input).small()),
                            )
                            .child(div().text_xs().text_color(muted_fg).child("–"))
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.max_year_input).small()),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .gap_1p5()
                    .child(section_header("DURATION (sec or mm:ss)", muted_fg, None))
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.min_dur_input).small()),
                            )
                            .child(div().text_xs().text_color(muted_fg).child("–"))
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.max_dur_input).small()),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .gap_1p5()
                    .child(section_header("AUDIO QUALITY", muted_fg, None))
                    .child(lossless_chips),
            )
            .children(genres_section)
            .children(artists_section)
            .children(albums_section)
            .children(sources_section)
            .children(formats_section);

        // Right pane: Live Preview & Individual Track Selection
        let visible_count = self.evaluation.visible.len();
        let selected_count = self.evaluation.selected_count;
        let duration_label = if self.evaluation.total_duration_ms > 0 {
            format!(" · {}", fmt_total(self.evaluation.total_duration_ms))
        } else {
            String::new()
        };
        let preview_summary: SharedString =
            format!("{selected_count} of {visible_count} tracks selected{duration_label}").into();

        let preview_header = h_flex()
            .w_full()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(border)
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(fg)
                    .child(preview_summary),
            )
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        Button::new("merge-select-all")
                            .xsmall()
                            .ghost()
                            .disabled(visible_count == 0 || selected_count == visible_count)
                            .label(strings.merge_select_all.clone())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.select_all_visible(true, cx);
                            })),
                    )
                    .child(
                        Button::new("merge-deselect-all")
                            .xsmall()
                            .ghost()
                            .disabled(selected_count == 0)
                            .label(strings.merge_deselect_all.clone())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.select_all_visible(false, cx);
                            })),
                    ),
            );

        let preview_body: AnyElement = if visible_count == 0 {
            v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .p_6()
                .child(
                    div()
                        .text_sm()
                        .text_color(muted_fg)
                        .child(strings.merge_no_matching_tracks.clone()),
                )
                .into_any_element()
        } else {
            let row_sizes = self.row_sizes.clone();
            v_flex()
                .relative()
                .flex_1()
                .child(
                    v_virtual_list(
                        cx.entity().clone(),
                        "merge-preview-tracks",
                        row_sizes,
                        move |view, range, _, cx| {
                            range
                                .map(|ix| {
                                    render_preview_row(
                                        view, ix, fg, muted_fg, border, list_hover, primary,
                                        primary_fg, cx,
                                    )
                                })
                                .collect::<Vec<_>>()
                        },
                    )
                    .track_scroll(&self.preview_scroll)
                    .flex_1(),
                )
                .scrollbar(&self.preview_scroll, ScrollbarAxis::Vertical)
                .into_any_element()
        };

        let preview_pane = v_flex()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .rounded(px(8.))
            .border_1()
            .border_color(border)
            .overflow_hidden()
            .child(preview_header)
            .child(preview_body);

        v_flex()
            .w_full()
            .gap_3()
            .child(source_row)
            .child(destination_row)
            .children(delete_warning)
            .child(
                h_flex()
                    .w_full()
                    .h(px(BODY_HEIGHT))
                    .gap_3()
                    .child(filter_pane)
                    .child(preview_pane),
            )
            .into_any_element()
    }
}

#[allow(clippy::too_many_arguments)]
fn render_preview_row(
    view: &MergePlaylistsView,
    ix: usize,
    fg: Hsla,
    muted_fg: Hsla,
    border: Hsla,
    list_hover: Hsla,
    primary: Hsla,
    primary_fg: Hsla,
    cx: &mut Context<MergePlaylistsView>,
) -> AnyElement {
    let entry = &view.evaluation.visible[ix];
    let track = &entry.candidate.meta.track;
    let track_id = track.id;
    let included = entry.included;
    let origin = entry.candidate.origin;

    let mut subtitle_parts: Vec<String> = Vec::new();
    let artist = entry.candidate.meta.artist_display();
    if !artist.is_empty() {
        subtitle_parts.push(artist);
    }
    if let Some(album) = &entry.candidate.meta.album
        && !album.is_empty()
    {
        subtitle_parts.push(album.clone());
    }
    if let Some(genre) = entry.candidate.meta.genres.first() {
        subtitle_parts.push(genre.clone());
    }
    if let Some(year) = track.year.filter(|&y| y > 0) {
        subtitle_parts.push(year.to_string());
    }
    let subtitle: SharedString = subtitle_parts.join(" · ").into();
    let duration = fmt_duration(track.duration_ms);

    let (badge_bg, badge_fg) = match origin {
        TrackOrigin::Both => (primary, primary_fg),
        TrackOrigin::OnlyA => (primary.opacity(0.18), primary),
        TrackOrigin::OnlyB => (muted_fg.opacity(0.18), fg),
    };

    h_flex()
        .id(("merge-track-row", ix))
        .w_full()
        .h(px(PREVIEW_ROW_HEIGHT))
        .px_3()
        .gap_2p5()
        .items_center()
        .border_b_1()
        .border_color(border.opacity(0.55))
        .cursor_pointer()
        .when(!included, |d| d.opacity(0.52))
        .hover(move |s| s.bg(list_hover))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.toggle_track(track_id, cx);
        }))
        .child(
            Checkbox::new(("merge-track-check", ix))
                .checked(included)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_track(track_id, cx);
                })),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .child(
                    div()
                        .text_sm()
                        .text_color(fg)
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(track.title.clone()),
                )
                .when(!subtitle.is_empty(), |col| {
                    col.child(
                        div()
                            .text_xs()
                            .text_color(muted_fg)
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(subtitle),
                    )
                }),
        )
        .when(track.liked, |row| {
            row.child(
                svg()
                    .path("icons/s1-heart-fill.svg")
                    .size(px(12.))
                    .flex_shrink_0()
                    .text_color(primary),
            )
        })
        .when_some(entry.candidate.meta.format.clone(), |row, fmt| {
            row.child(
                div()
                    .flex_shrink_0()
                    .px_1p5()
                    .py(px(1.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(border)
                    .text_size(px(10.))
                    .text_color(muted_fg)
                    .child(fmt),
            )
        })
        .child(
            div()
                .flex_shrink_0()
                .px_1p5()
                .py(px(1.))
                .rounded(px(4.))
                .bg(badge_bg)
                .text_size(px(10.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(badge_fg)
                .child(SharedString::new_static(origin.badge())),
        )
        .child(
            div()
                .flex_shrink_0()
                .w(px(40.))
                .text_right()
                .text_xs()
                .text_color(muted_fg)
                .child(duration),
        )
        .into_any_element()
}

pub fn open_merge_playlists_dialog(initial_a: Option<i64>, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| MergePlaylistsView::new(initial_a, window, cx));
    let strings = playlist_features_strings();
    window.open_dialog(cx, move |dialog, window, cx| {
        let viewport_w = f32::from(window.viewport_size().width);
        let width = DIALOG_WIDTH.min((viewport_w - 48.).max(640.));
        let state = view.read(cx);
        let can_create = state.can_create(cx);
        let selected_count = state.evaluation.selected_count;
        let delete_originals = state.delete_originals;
        let count_note: SharedString = strings.merge_tracks_will_be_added(selected_count).into();
        let confirm_label = if delete_originals {
            strings.merge_confirm_delete.clone()
        } else {
            strings.merge_confirm_create.clone()
        };
        let committer = view.clone();
        let mut confirm_btn = Button::new("merge-playlists-ok")
            .label(confirm_label)
            .disabled(!can_create)
            .on_click(|_, window, cx| {
                window.dispatch_action(Box::new(Confirm { secondary: false }), cx)
            });
        confirm_btn = if delete_originals {
            confirm_btn.danger()
        } else {
            confirm_btn.primary()
        };

        dialog
            .w(px(width))
            .close_button(false)
            .title(strings.merge_dialog_title.clone())
            .child(view.clone())
            .footer(
                DialogFooter::new()
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(Colors::muted_foreground(cx))
                            .child(count_note),
                    )
                    .child(
                        Button::new("merge-playlists-cancel")
                            .label(tr().cancel.clone())
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(Cancel), cx)),
                    )
                    .child(confirm_btn),
            )
            .on_ok(move |_, window, cx| committer.update(cx, |this, cx| this.commit(window, cx)))
    });
}
