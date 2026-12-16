use std::rc::Rc;
use std::sync::Arc;

use gpui::{Context, Image, InteractiveElement, IntoElement, ParentElement, Styled, Window, px};
use gpui_component::Icon;
use gpui_component::menu::{ContextMenuExt, PopupMenu, PopupMenuItem};
use ui_resources::i18n::playlist_features_strings;

use crate::library_views::playlist_appearance_dialog::open_playlist_appearance_dialog;
use crate::library_views::playlist_edit_dialog::{
    open_create_group_dialog, open_delete_group_dialog, open_delete_playlist_dialog,
    open_edit_playlist_dialog, open_rename_group_dialog,
};
use crate::library_views::playlist_merge_dialog::open_merge_playlists_dialog;
use crate::remote_settings::{has_playlist_import_sources, refresh_playlist};
use crate::services::Services;
use crate::settings_store::SettingsStore;

const GROUP_SUBMENU_MAX_H: f32 = 320.;

#[derive(Clone)]
pub struct PlaylistMenu {
    pub summary: music_library::PlaylistSummary,
    pub auto_covers: Vec<Arc<Image>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlaylistMenuEntry {
    EditNameAndCover,
    ThemeAndSpectrum,
    MergeWith,
    Pin,
    Unpin,
    MoveToGroup,
    Refresh,
    Delete,
    Separator,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct PlaylistMenuFacts {
    pub file_backed: bool,
    pub pinned: bool,
    pub remote_linked: bool,
    pub has_import_sources: bool,
}

pub(crate) fn entries(f: &PlaylistMenuFacts) -> Vec<PlaylistMenuEntry> {
    let show_refresh = f.file_backed || f.remote_linked || f.has_import_sources;
    let groups: [&[(bool, PlaylistMenuEntry)]; 2] = [
        &[
            (true, PlaylistMenuEntry::EditNameAndCover),
            (true, PlaylistMenuEntry::ThemeAndSpectrum),
            (true, PlaylistMenuEntry::MergeWith),
            (!f.pinned, PlaylistMenuEntry::Pin),
            (f.pinned, PlaylistMenuEntry::Unpin),
            (true, PlaylistMenuEntry::MoveToGroup),
            (show_refresh, PlaylistMenuEntry::Refresh),
        ],
        &[(!f.file_backed, PlaylistMenuEntry::Delete)],
    ];
    let mut out = Vec::new();
    for group in groups {
        let mut picked = group
            .iter()
            .filter(|(on, _)| *on)
            .map(|(_, entry)| *entry)
            .peekable();
        if picked.peek().is_none() {
            continue;
        }
        if !out.is_empty() {
            out.push(PlaylistMenuEntry::Separator);
        }
        out.extend(picked);
    }
    out
}

fn icon(path: &'static str) -> Icon {
    Icon::default().path(path)
}

pub fn playlist_context_menu<E>(row: E, menu: PlaylistMenu) -> impl IntoElement
where
    E: InteractiveElement + ParentElement + Styled + IntoElement + 'static,
{
    let menu = Rc::new(menu);
    row.context_menu(move |popup, window, cx| build_playlist_menu(popup, &menu, window, cx))
}

fn build_playlist_menu(
    mut popup: PopupMenu,
    menu: &Rc<PlaylistMenu>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let summary = &menu.summary;
    let has_import_sources = has_playlist_import_sources(cx.global::<SettingsStore>());
    let facts = PlaylistMenuFacts {
        file_backed: summary.file_path.is_some(),
        pinned: summary.pinned,
        remote_linked: summary.source_id.is_some() && summary.remote_id.is_some(),
        has_import_sources,
    };
    let strings = playlist_features_strings();
    let playlist_id = summary.id;

    for entry in entries(&facts) {
        popup = match entry {
            PlaylistMenuEntry::Separator => popup.separator(),
            PlaylistMenuEntry::EditNameAndCover => {
                let summary = summary.clone();
                let auto_covers = menu.auto_covers.clone();
                popup.item(
                    PopupMenuItem::new(strings.edit_name_and_cover.clone())
                        .icon(icon("icons/s1-pencil.svg"))
                        .on_click(move |_, window, cx| {
                            open_edit_playlist_dialog(
                                summary.clone(),
                                auto_covers.clone(),
                                window,
                                cx,
                            );
                        }),
                )
            }
            PlaylistMenuEntry::ThemeAndSpectrum => {
                let summary = summary.clone();
                popup.item(
                    PopupMenuItem::new(strings.theme_and_spectrum.clone())
                        .icon(icon("icons/palette.svg"))
                        .on_click(move |_, window, cx| {
                            open_playlist_appearance_dialog(summary.clone(), window, cx);
                        }),
                )
            }
            PlaylistMenuEntry::MergeWith => popup.item(
                PopupMenuItem::new(strings.merge_with.clone())
                    .icon(icon("icons/merge.svg"))
                    .on_click(move |_, window, cx| {
                        open_merge_playlists_dialog(Some(playlist_id), window, cx);
                    }),
            ),
            PlaylistMenuEntry::Pin | PlaylistMenuEntry::Unpin => {
                let next_pinned = entry == PlaylistMenuEntry::Pin;
                let label = if next_pinned {
                    strings.pin.clone()
                } else {
                    strings.unpin.clone()
                };
                popup.item(
                    PopupMenuItem::new(label)
                        .icon(icon("icons/s1-pin.svg"))
                        .on_click(move |_, _, cx| {
                            cx.global::<Services>()
                                .library
                                .set_playlist_pinned(playlist_id, next_pinned);
                        }),
                )
            }
            PlaylistMenuEntry::MoveToGroup => {
                let current_group = summary.group_id;
                popup.submenu_with_icon(
                    Some(icon("icons/folder.svg")),
                    strings.move_to_group.clone(),
                    window,
                    cx,
                    move |sub, window, cx| {
                        group_submenu(sub, playlist_id, current_group, window, cx)
                    },
                )
            }
            PlaylistMenuEntry::Refresh => popup.item(
                PopupMenuItem::new(strings.refresh.clone())
                    .icon(icon("icons/refresh.svg"))
                    .on_click(move |_, _, cx| {
                        refresh_playlist(playlist_id, cx);
                    }),
            ),
            PlaylistMenuEntry::Delete => {
                let name = summary.name.clone();
                popup.item(
                    PopupMenuItem::new(strings.delete.clone())
                        .icon(icon("icons/s1-trash.svg"))
                        .on_click(move |_, window, cx| {
                            open_delete_playlist_dialog(playlist_id, name.clone(), window, cx);
                        }),
                )
            }
        };
    }

    popup
}

fn group_submenu(
    mut sub: PopupMenu,
    playlist_id: i64,
    current_group: Option<i64>,
    _window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let strings = playlist_features_strings();
    let library = cx.global::<Services>().library.clone();
    let groups = library.playlist_groups();
    let mut had_items = false;

    for group in groups {
        had_items = true;
        let group_id = group.id;
        let selected = current_group == Some(group_id);
        let library = library.clone();
        sub = sub.item(PopupMenuItem::new(group.name).checked(selected).on_click(
            move |_, _, _| {
                if !selected {
                    library.set_playlist_group(playlist_id, Some(group_id));
                }
            },
        ));
    }

    if current_group.is_some() {
        had_items = true;
        let library = library.clone();
        sub = sub.item(
            PopupMenuItem::new(strings.remove_from_group.clone())
                .icon(icon("icons/s1-x.svg"))
                .on_click(move |_, _, _| {
                    library.set_playlist_group(playlist_id, None);
                }),
        );
    }

    if had_items {
        sub = sub.separator();
    }

    sub.item(
        PopupMenuItem::new(strings.new_group.clone())
            .icon(icon("icons/s1-plus.svg"))
            .on_click(move |_, window, cx| {
                open_create_group_dialog(Some(playlist_id), window, cx);
            }),
    )
    .max_h(px(GROUP_SUBMENU_MAX_H))
    .scrollable(true)
}

pub fn group_header_context_menu<E>(row: E, group: music_library::PlaylistGroup) -> impl IntoElement
where
    E: InteractiveElement + ParentElement + Styled + IntoElement + 'static,
{
    row.context_menu(move |popup, _window, _cx| {
        let strings = playlist_features_strings();
        let for_rename = group.clone();
        let group_id = group.id;
        popup
            .item(
                PopupMenuItem::new(strings.rename_group.clone())
                    .icon(icon("icons/s1-pencil.svg"))
                    .on_click(move |_, window, cx| {
                        open_rename_group_dialog(for_rename.clone(), window, cx);
                    }),
            )
            .separator()
            .item(
                PopupMenuItem::new(strings.delete_group.clone())
                    .icon(icon("icons/s1-trash.svg"))
                    .on_click(move |_, window, cx| {
                        open_delete_group_dialog(group_id, window, cx);
                    }),
            )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpinned_own_playlist_without_sources_hides_refresh() {
        let got = entries(&PlaylistMenuFacts {
            file_backed: false,
            pinned: false,
            remote_linked: false,
            has_import_sources: false,
        });
        assert_eq!(
            got,
            vec![
                PlaylistMenuEntry::EditNameAndCover,
                PlaylistMenuEntry::ThemeAndSpectrum,
                PlaylistMenuEntry::MergeWith,
                PlaylistMenuEntry::Pin,
                PlaylistMenuEntry::MoveToGroup,
                PlaylistMenuEntry::Separator,
                PlaylistMenuEntry::Delete,
            ]
        );
    }

    #[test]
    fn pinned_remote_playlist_shows_unpin_refresh_and_delete() {
        let got = entries(&PlaylistMenuFacts {
            file_backed: false,
            pinned: true,
            remote_linked: true,
            has_import_sources: false,
        });
        assert_eq!(
            got,
            vec![
                PlaylistMenuEntry::EditNameAndCover,
                PlaylistMenuEntry::ThemeAndSpectrum,
                PlaylistMenuEntry::MergeWith,
                PlaylistMenuEntry::Unpin,
                PlaylistMenuEntry::MoveToGroup,
                PlaylistMenuEntry::Refresh,
                PlaylistMenuEntry::Separator,
                PlaylistMenuEntry::Delete,
            ]
        );
    }

    #[test]
    fn unlinked_playlist_with_configured_import_sources_shows_refresh() {
        let got = entries(&PlaylistMenuFacts {
            file_backed: false,
            pinned: false,
            remote_linked: false,
            has_import_sources: true,
        });
        assert_eq!(
            got,
            vec![
                PlaylistMenuEntry::EditNameAndCover,
                PlaylistMenuEntry::ThemeAndSpectrum,
                PlaylistMenuEntry::MergeWith,
                PlaylistMenuEntry::Pin,
                PlaylistMenuEntry::MoveToGroup,
                PlaylistMenuEntry::Refresh,
                PlaylistMenuEntry::Separator,
                PlaylistMenuEntry::Delete,
            ]
        );
    }

    #[test]
    fn file_backed_playlist_shows_edit_pin_group_refresh_and_omits_delete() {
        let got = entries(&PlaylistMenuFacts {
            file_backed: true,
            pinned: false,
            remote_linked: false,
            has_import_sources: false,
        });
        assert_eq!(
            got,
            vec![
                PlaylistMenuEntry::EditNameAndCover,
                PlaylistMenuEntry::ThemeAndSpectrum,
                PlaylistMenuEntry::MergeWith,
                PlaylistMenuEntry::Pin,
                PlaylistMenuEntry::MoveToGroup,
                PlaylistMenuEntry::Refresh,
            ]
        );
    }
}
