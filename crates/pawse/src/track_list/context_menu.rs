//! The right-click menu of a track row. Every entry goes through the code path of the
//! control it mirrors: the row click (Play), the row buttons (queue, playlist, heart,
//! pencil, "x"), the album-header and now-playing links (Go to artist / album).

use std::rc::Rc;

use gpui::{
    App, AppContext, Context, Entity, EventEmitter, Global, InteractiveElement, IntoElement,
    ParentElement, Styled, WeakEntity, Window, px,
};
use gpui_component::Icon;
use gpui_component::menu::{ContextMenuExt, PopupMenu, PopupMenuItem};
use music_library::{AllTracksSort, Track};
use ui_resources::i18n::{playlist_features_strings, track_menu_strings, view_menu_strings};

use super::{
    append_tracks_to_queue, open_playlist_popup, remove_track_from_playlist, toggle_liked,
};
use crate::localization::tr;
use crate::now_playing::{NavigateToAlbumRequested, NavigateToArtistRequested};
use crate::services::Services;
use crate::settings_store::SettingsStore;

const PLAYLIST_SUBMENU_MAX_H: f32 = 320.;

/// Where the row is drawn; decides the entries that only make sense there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuPlace {
    /// A library page: album, artist, genre, Liked, a folder playlist.
    /// `album_page` drops Go to album and `page_artist` that artist from Go to artist: the
    /// page already open.
    Library {
        album_page: bool,
        page_artist: Option<i64>,
    },
    /// The All Tracks library page: offers the same actions as `Library`, plus a "Sort by" submenu.
    AllTracks,
    /// An own playlist's page: adds Remove from playlist.
    Playlist(i64),
    /// The queue panel: adds Remove from queue. `navigable` is false in the mini player,
    /// which has no library to go to.
    Queue { navigable: bool },
}

pub type MenuAction = Rc<dyn Fn(&mut Window, &mut App)>;

/// A [`MenuAction`] that runs `f` on the view that drew the row, like `cx.listener` does for
/// the row's click.
pub fn view_action<V: 'static>(
    view: WeakEntity<V>,
    f: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> MenuAction {
    Rc::new(move |window, cx| {
        let _ = view.update(cx, |this, cx| f(this, window, cx));
    })
}

/// What a row hands to [`track_context_menu`]. Built per visible row like the row's click
/// listener; everything else (settings, artists, playlists) is read when the menu opens.
pub struct TrackMenu {
    pub track: Rc<Track>,
    /// The row's heart state, so Like / Unlike matches what the row shows.
    pub liked: bool,
    pub place: MenuPlace,
    /// The row's own click.
    pub play: MenuAction,
    /// The row's "x" in the queue; ignored elsewhere.
    pub remove_from_queue: Option<MenuAction>,
}

/// Wraps a row so a right click (a long press on touch) opens its track menu.
pub fn track_context_menu<E>(row: E, menu: TrackMenu) -> impl IntoElement
where
    E: InteractiveElement + ParentElement + Styled + IntoElement + 'static,
{
    let menu = Rc::new(menu);
    row.context_menu(move |popup, window, cx| build_menu(popup, &menu, window, cx))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Entry {
    Play,
    AddToQueue,
    AddToPlaylist,
    Like,
    Unlike,
    GoToArtist,
    GoToAlbum,
    Details,
    DetectChords,
    EditTags,
    Reveal,
    RemoveFromPlaylist,
    RemoveFromQueue,
    SortBy,
    Separator,
}

/// Everything [`entries`] decides on, gathered when the menu opens.
#[derive(Clone, Copy, Debug)]
pub(crate) struct MenuFacts {
    pub place: MenuPlace,
    pub available: bool,
    pub local: bool,
    pub has_album: bool,
    pub has_artist: bool,
    pub liked: bool,
    pub liked_enabled: bool,
    pub playlists_enabled: bool,
    pub tag_editor_enabled: bool,
}

/// The menu's entries in order, groups split by one separator. An entry is offered where
/// its row control would be: the heart only with Liked on, the "+" only with playlists on,
/// the pencil only for local files with the tag editor on.
pub(crate) fn entries(f: &MenuFacts) -> Vec<Entry> {
    let navigable = !matches!(f.place, MenuPlace::Queue { navigable: false });
    let album_page = matches!(
        f.place,
        MenuPlace::Library {
            album_page: true,
            ..
        }
    );
    let groups: [&[(bool, Entry)]; 6] = [
        &[(f.available, Entry::Play), (true, Entry::AddToQueue)],
        &[
            (f.playlists_enabled, Entry::AddToPlaylist),
            (f.liked_enabled && !f.liked, Entry::Like),
            (f.liked_enabled && f.liked, Entry::Unlike),
        ],
        &[
            (navigable && f.has_artist, Entry::GoToArtist),
            (navigable && f.has_album && !album_page, Entry::GoToAlbum),
        ],
        &[
            (true, Entry::Details),
            (true, Entry::DetectChords),
            (f.tag_editor_enabled && f.local, Entry::EditTags),
            (f.local, Entry::Reveal),
        ],
        &[(matches!(f.place, MenuPlace::AllTracks), Entry::SortBy)],
        &[
            (
                matches!(f.place, MenuPlace::Playlist(_)),
                Entry::RemoveFromPlaylist,
            ),
            (
                matches!(f.place, MenuPlace::Queue { .. }),
                Entry::RemoveFromQueue,
            ),
        ],
    ];
    let mut out = Vec::new();
    for group in groups {
        let mut picked = group
            .iter()
            .filter(|(on, _)| *on)
            .map(|(_, e)| *e)
            .peekable();
        if picked.peek().is_none() {
            continue;
        }
        if !out.is_empty() {
            out.push(Entry::Separator);
        }
        out.extend(picked);
    }
    out
}

fn icon(path: &'static str) -> Icon {
    Icon::default().path(path)
}

fn build_menu(
    mut popup: PopupMenu,
    menu: &Rc<TrackMenu>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let track = &menu.track;
    let settings = cx.global::<SettingsStore>();
    let (liked_enabled, playlists_enabled, tag_editor_enabled) = (
        settings.liked_enabled(),
        settings.playlists_enabled(),
        settings.tag_editor_enabled(),
    );
    let artists = other_artists(
        cx.global::<Services>()
            .library
            .unique_track_artists(track.id),
        menu.place,
    );
    let facts = MenuFacts {
        place: menu.place,
        available: track.available,
        local: track.local_file().is_some(),
        has_album: track.album_id.is_some(),
        has_artist: !artists.is_empty(),
        liked: menu.liked,
        liked_enabled,
        playlists_enabled,
        tag_editor_enabled,
    };
    let s = track_menu_strings();
    let track_id = track.id;
    for entry in entries(&facts) {
        popup = match entry {
            Entry::Separator => popup.separator(),
            Entry::Play => {
                let play = menu.play.clone();
                popup.item(
                    PopupMenuItem::new(tr().play.clone())
                        .icon(icon("icons/play.svg"))
                        .on_click(move |_, window, cx| play(window, cx)),
                )
            }
            Entry::AddToQueue => {
                let track = track.clone();
                popup.item(
                    PopupMenuItem::new(tr().add_to_queue.clone())
                        .icon(icon("icons/add-queue.svg"))
                        .on_click(move |_, _, cx| append_tracks_to_queue(vec![track.clone()], cx)),
                )
            }
            Entry::AddToPlaylist => popup.submenu_with_icon(
                Some(icon("icons/s1-playlists.svg")),
                tr().add_to_playlist.clone(),
                window,
                cx,
                move |sub, window, cx| playlist_submenu(sub, track_id, window, cx),
            ),
            Entry::Like | Entry::Unlike => {
                let liked = entry == Entry::Unlike;
                let (label, path) = if liked {
                    (tr().remove_from_liked.clone(), "icons/s1-heart-fill.svg")
                } else {
                    (tr().add_to_liked.clone(), "icons/s1-heart.svg")
                };
                popup.item(
                    PopupMenuItem::new(label)
                        .icon(icon(path))
                        .on_click(move |_, _, cx| toggle_liked(track_id, liked, cx)),
                )
            }
            Entry::GoToArtist => artist_entry(popup, &artists, track_id, window, cx),
            Entry::GoToAlbum => {
                let album_id = track.album_id;
                popup.item(
                    PopupMenuItem::new(s.go_to_album.clone())
                        .icon(icon("icons/s1-albums.svg"))
                        .on_click(move |_, _, cx| {
                            if let Some(album_id) = album_id {
                                emit_nav(NavigateToAlbumRequested { album_id }, cx);
                            }
                        }),
                )
            }
            Entry::Details => {
                let track = track.clone();
                popup.item(
                    PopupMenuItem::new(s.details.clone())
                        .icon(icon("icons/info.svg"))
                        .on_click(move |_, window, cx| {
                            crate::track_details::open(track.clone(), window, cx)
                        }),
                )
            }
            Entry::DetectChords => {
                let track = track.clone();
                popup.item(
                    PopupMenuItem::new("Detect Chords & Notes (MIDI)…")
                        .icon(icon("icons/s1-spectrum.svg"))
                        .on_click(move |_, _, cx| {
                            emit_nav(
                                AnalyzeChordsRequested {
                                    track: track.clone(),
                                },
                                cx,
                            );
                        }),
                )
            }
            Entry::EditTags => {
                let track = track.clone();
                popup.item(
                    PopupMenuItem::new(tr().edit_tags.clone())
                        .icon(icon("icons/s1-pencil.svg"))
                        .on_click(move |_, window, cx| {
                            crate::tag_editor_view::open_for_track(track.clone(), window, cx)
                        }),
                )
            }
            Entry::Reveal => {
                let track = track.clone();
                popup.item(
                    PopupMenuItem::new(tr().reveal_folder.clone())
                        .icon(icon("icons/folder.svg"))
                        .on_click(move |_, _, _| {
                            if let Some(path) = track.local_file() {
                                reveal_file(path);
                            }
                        }),
                )
            }
            Entry::RemoveFromPlaylist => {
                let MenuPlace::Playlist(playlist_id) = menu.place else {
                    continue;
                };
                popup.item(
                    PopupMenuItem::new(tr().remove_from_playlist.clone())
                        .icon(icon("icons/s1-x.svg"))
                        .on_click(move |_, _, cx| {
                            remove_track_from_playlist(track_id, playlist_id, cx)
                        }),
                )
            }
            Entry::RemoveFromQueue => {
                let Some(remove) = menu.remove_from_queue.clone() else {
                    continue;
                };
                popup.item(
                    PopupMenuItem::new(tr().remove_from_queue.clone())
                        .icon(icon("icons/s1-x.svg"))
                        .on_click(move |_, window, cx| remove(window, cx)),
                )
            }
            Entry::SortBy => popup.submenu_with_icon(
                Some(icon("icons/s1-sort.svg")),
                view_menu_strings().sort_by.clone(),
                window,
                cx,
                |sub, _, cx| build_all_tracks_sort_menu(sub, cx),
            ),
        };
    }
    popup
}

pub fn all_tracks_sort_label(sort: AllTracksSort) -> gpui::SharedString {
    let vm = view_menu_strings();
    let pf = playlist_features_strings();
    match sort {
        AllTracksSort::Title => vm.title.clone(),
        AllTracksSort::Artist => vm.artist.clone(),
        AllTracksSort::Album => vm.album.clone(),
        AllTracksSort::Year => vm.year.clone(),
        AllTracksSort::Duration => track_menu_strings().duration.clone(),
        AllTracksSort::DateAdded => pf.sort_date_added.clone(),
        AllTracksSort::TrackNumber => pf.sort_track_number.clone(),
    }
}

pub fn build_all_tracks_sort_menu(mut popup: PopupMenu, cx: &App) -> PopupMenu {
    let (current, desc) = cx.global::<SettingsStore>().all_tracks_sort();
    let pf = playlist_features_strings();
    for sort in AllTracksSort::ALL {
        let active = sort == current;
        popup = popup.item(
            PopupMenuItem::new(all_tracks_sort_label(sort))
                .checked(active)
                .on_click(move |_, _, cx| {
                    let (cur, cur_desc) = cx.global::<SettingsStore>().all_tracks_sort();
                    let (next_sort, next_desc) = AllTracksSort::select(cur, cur_desc, sort);
                    if let Err(e) = cx
                        .global_mut::<SettingsStore>()
                        .set_all_tracks_sort(next_sort, next_desc)
                    {
                        crate::settings_store::notify_save_error(cx, e);
                    }
                }),
        );
    }
    popup
        .separator()
        .item(
            PopupMenuItem::new(pf.sort_ascending.clone())
                .checked(!desc)
                .on_click(move |_, _, cx| {
                    let (cur, _) = cx.global::<SettingsStore>().all_tracks_sort();
                    if let Err(e) = cx
                        .global_mut::<SettingsStore>()
                        .set_all_tracks_sort(cur, false)
                    {
                        crate::settings_store::notify_save_error(cx, e);
                    }
                }),
        )
        .item(
            PopupMenuItem::new(pf.sort_descending.clone())
                .checked(desc)
                .on_click(move |_, _, cx| {
                    let (cur, _) = cx.global::<SettingsStore>().all_tracks_sort();
                    if let Err(e) = cx
                        .global_mut::<SettingsStore>()
                        .set_all_tracks_sort(cur, true)
                    {
                        crate::settings_store::notify_save_error(cx, e);
                    }
                }),
        )
}

/// The track's artists Go to artist offers: all but the artist whose page the row is on.
fn other_artists(mut artists: Vec<(i64, String)>, place: MenuPlace) -> Vec<(i64, String)> {
    if let MenuPlace::Library {
        page_artist: Some(page),
        ..
    } = place
    {
        artists.retain(|(id, _)| *id != page);
    }
    artists
}

/// One artist: a plain entry. Several (a feature, a duet): a submenu naming each.
fn artist_entry(
    popup: PopupMenu,
    artists: &[(i64, String)],
    track_id: i64,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let label = track_menu_strings().go_to_artist.clone();
    let go = move |artist_id: i64| {
        move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
            emit_nav(
                NavigateToArtistRequested {
                    artist_id,
                    track_id: Some(track_id),
                },
                cx,
            )
        }
    };
    if let [(artist_id, _)] = artists {
        return popup.item(
            PopupMenuItem::new(label)
                .icon(icon("icons/s1-artists.svg"))
                .on_click(go(*artist_id)),
        );
    }
    let artists = artists.to_vec();
    popup.submenu_with_icon(
        Some(icon("icons/s1-artists.svg")),
        label,
        window,
        cx,
        move |sub, _, _| {
            artists.iter().fold(sub, |sub, (artist_id, name)| {
                sub.item(PopupMenuItem::new(name.clone()).on_click(go(*artist_id)))
            })
        },
    )
}

/// Own playlists (folder playlists are read-only), ticked where the track already is, then
/// "Create new playlist…", which opens the playlist popup on its create form. A click adds
/// the track the way the popup does.
fn playlist_submenu(
    sub: PopupMenu,
    track_id: i64,
    _: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let library = cx.global::<Services>().library.clone();
    let containing = library.playlists_containing_track(track_id);
    let sub =
        library
            .playlists()
            .into_iter()
            .filter(|playlist| playlist.file_path.is_none())
            .fold(sub, |sub, playlist| {
                let playlist_id = playlist.id;
                let already = containing.contains(&playlist_id);
                let library = library.clone();
                sub.item(PopupMenuItem::new(playlist.name).checked(already).on_click(
                    move |_, _, _| {
                        if !already {
                            library.add_tracks_to_playlist(playlist_id, &[track_id]);
                        }
                    },
                ))
            });
    sub.separator()
        .item(
            PopupMenuItem::new(tr().create_new_playlist.clone())
                .icon(icon("icons/s1-plus.svg"))
                .on_click(move |_, window, cx| {
                    open_playlist_popup(vec![track_id], window.mouse_position(), true, cx)
                }),
        )
        .max_h(px(PLAYLIST_SUBMENU_MAX_H))
        .scrollable(true)
}

/// Carries the menu's Go to artist / album / Chord detection to `MainView`, which
/// routes them like the now-playing links. A global rather than a field of `Services`:
/// only `MainView` listens.
#[derive(Clone, Debug)]
pub struct AnalyzeChordsRequested {
    pub track: Rc<Track>,
}

pub struct TrackNavBus;

impl EventEmitter<NavigateToAlbumRequested> for TrackNavBus {}
impl EventEmitter<NavigateToArtistRequested> for TrackNavBus {}
impl EventEmitter<AnalyzeChordsRequested> for TrackNavBus {}

struct TrackNavGlobal(Entity<TrackNavBus>);

impl Global for TrackNavGlobal {}

pub fn track_nav_bus(cx: &mut App) -> Entity<TrackNavBus> {
    if let Some(bus) = cx.try_global::<TrackNavGlobal>() {
        return bus.0.clone();
    }
    let bus = cx.new(|_| TrackNavBus);
    cx.set_global(TrackNavGlobal(bus.clone()));
    bus
}

fn emit_nav<E: 'static>(event: E, cx: &mut App)
where
    TrackNavBus: EventEmitter<E>,
{
    let bus = track_nav_bus(cx);
    bus.update(cx, |_, cx| cx.emit(event));
}

/// Shows the file selected in the system file manager; on Linux, where there is no common
/// way to select it, opens its folder.
fn reveal_file(path: &std::path::Path) {
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open")
        .arg("-R")
        .arg(path)
        .spawn();
    #[cfg(target_os = "windows")]
    let result = {
        let mut select = std::ffi::OsString::from("/select,");
        select.push(path);
        std::process::Command::new("explorer").arg(select).spawn()
    };
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let result = std::process::Command::new("xdg-open")
        .arg(path.parent().unwrap_or(path))
        .spawn();
    if let Err(e) = result {
        log::warn!("track menu: reveal {}: {e}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, MenuFacts, MenuPlace, entries, other_artists};
    use Entry::*;

    const LIBRARY: MenuPlace = MenuPlace::Library {
        album_page: false,
        page_artist: None,
    };

    fn facts(place: MenuPlace) -> MenuFacts {
        MenuFacts {
            place,
            available: true,
            local: true,
            has_album: true,
            has_artist: true,
            liked: false,
            liked_enabled: true,
            playlists_enabled: true,
            tag_editor_enabled: true,
        }
    }

    #[test]
    fn library_row_offers_everything_but_the_removals() {
        assert_eq!(
            entries(&facts(LIBRARY)),
            [
                Play,
                AddToQueue,
                Separator,
                AddToPlaylist,
                Like,
                Separator,
                GoToArtist,
                GoToAlbum,
                Separator,
                Details,
                DetectChords,
                EditTags,
                Reveal,
            ]
        );
    }

    #[test]
    fn album_page_has_no_go_to_album() {
        let list = entries(&facts(MenuPlace::Library {
            album_page: true,
            page_artist: None,
        }));
        assert!(!list.contains(&GoToAlbum));
        assert!(list.contains(&GoToArtist));
    }

    #[test]
    fn playlist_row_ends_with_remove_from_playlist() {
        let list = entries(&facts(MenuPlace::Playlist(7)));
        assert_eq!(list.last(), Some(&RemoveFromPlaylist));
        assert!(!list.contains(&RemoveFromQueue));
    }

    #[test]
    fn queue_row_ends_with_remove_from_queue() {
        let list = entries(&facts(MenuPlace::Queue { navigable: true }));
        assert_eq!(list.last(), Some(&RemoveFromQueue));
        assert!(!list.contains(&RemoveFromPlaylist));
    }

    #[test]
    fn mini_player_queue_cannot_navigate() {
        let list = entries(&facts(MenuPlace::Queue { navigable: false }));
        assert!(!list.contains(&GoToArtist));
        assert!(!list.contains(&GoToAlbum));
        assert_eq!(list.iter().filter(|e| **e == Separator).count(), 3);
    }

    #[test]
    fn like_label_follows_the_heart() {
        let mut f = facts(LIBRARY);
        f.liked = true;
        let list = entries(&f);
        assert!(list.contains(&Unlike) && !list.contains(&Like));
        f.liked_enabled = false;
        let list = entries(&f);
        assert!(!list.contains(&Unlike) && !list.contains(&Like));
    }

    #[test]
    fn server_track_has_no_file_entries() {
        let mut f = facts(LIBRARY);
        f.local = false;
        let list = entries(&f);
        assert!(!list.contains(&EditTags) && !list.contains(&Reveal));
        assert!(list.contains(&Details));
    }

    #[test]
    fn tag_editor_off_hides_edit_tags_only() {
        let mut f = facts(LIBRARY);
        f.tag_editor_enabled = false;
        let list = entries(&f);
        assert!(!list.contains(&EditTags) && list.contains(&Reveal));
    }

    #[test]
    fn unavailable_track_cannot_play_but_still_queues() {
        let mut f = facts(LIBRARY);
        f.available = false;
        let list = entries(&f);
        assert_eq!(list.first(), Some(&AddToQueue));
    }

    #[test]
    fn artist_page_leaves_out_its_own_artist() {
        let artists = vec![(1, "Gorillaz".to_string()), (2, "Lou Reed".to_string())];
        let page = MenuPlace::Library {
            album_page: false,
            page_artist: Some(1),
        };
        assert_eq!(
            other_artists(artists.clone(), page),
            [(2, "Lou Reed".to_string())]
        );
        assert_eq!(other_artists(artists.clone(), LIBRARY), artists);
        assert_eq!(
            other_artists(artists.clone(), MenuPlace::Queue { navigable: true }),
            artists
        );
    }

    #[test]
    fn empty_groups_leave_no_stray_separators() {
        let mut f = facts(LIBRARY);
        f.playlists_enabled = false;
        f.liked_enabled = false;
        f.has_artist = false;
        f.has_album = false;
        f.local = false;
        assert_eq!(
            entries(&f),
            [Play, AddToQueue, Separator, Details, DetectChords]
        );
    }

    #[test]
    fn all_tracks_menu_includes_sort_by_submenu_while_library_and_playlist_do_not() {
        let all_tracks = entries(&facts(MenuPlace::AllTracks));
        assert!(all_tracks.contains(&SortBy));
        assert!(!entries(&facts(LIBRARY)).contains(&SortBy));
        assert!(!entries(&facts(MenuPlace::Playlist(1))).contains(&SortBy));
    }
}
