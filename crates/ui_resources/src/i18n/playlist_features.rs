use gpui::SharedString;

use super::fill;

pub struct PlaylistFeaturesStrings {
    pub edit_name_and_cover: SharedString,
    pub pin: SharedString,
    pub unpin: SharedString,
    pub move_to_group: SharedString,
    pub remove_from_group: SharedString,
    pub new_group: SharedString,
    pub refresh: SharedString,
    pub delete: SharedString,
    pub edit_dialog_title: SharedString,
    pub name_label: SharedString,
    pub file_playlist_name_note: SharedString,
    pub cover_label: SharedString,
    pub choose_image: SharedString,
    pub use_auto_cover: SharedString,
    pub cover_failed_title: SharedString,
    pub cover_unreadable: SharedString,
    pub cover_bad_format: SharedString,
    pub cover_save_failed: SharedString,
    pub save: SharedString,
    pub new_group_tooltip: SharedString,
    pub new_group_title: SharedString,
    pub rename_group: SharedString,
    pub rename_group_title: SharedString,
    pub delete_group: SharedString,
    pub delete_group_title: SharedString,
    pub delete_group_message: SharedString,
    pub group_name_placeholder: SharedString,
    pub delete_playlist_title: SharedString,
    pub delete_playlist_message_t: SharedString,
    pub refresh_title: SharedString,
    pub refresh_updated_t: SharedString,
    pub refresh_not_found_t: SharedString,
    pub refresh_failed_title: SharedString,
    pub settings_title: SharedString,
    pub auto_track_label: SharedString,
    pub auto_track_desc: SharedString,
    pub interval_label: SharedString,
    pub interval_desc: SharedString,
    pub interval_15m: SharedString,
    pub interval_30m: SharedString,
    pub interval_1h: SharedString,
    pub interval_6h: SharedString,
    pub scope_label: SharedString,
    pub scope_desc: SharedString,
    pub scope_mine: SharedString,
    pub scope_all: SharedString,
    pub sources_label: SharedString,
    pub sources_desc: SharedString,
    pub no_sources_hint: SharedString,
    pub sync_now: SharedString,
    pub sync_now_desc: SharedString,
    pub sync_title: SharedString,
    pub sync_summary_t: SharedString,
    pub sync_up_to_date: SharedString,
    pub sync_failed_title: SharedString,
    pub sort_date_added: SharedString,
    pub sort_track_number: SharedString,
    pub sort_ascending: SharedString,
    pub sort_descending: SharedString,
    pub sort_shortest_first: SharedString,
    pub sort_longest_first: SharedString,
    pub sort_low_to_high: SharedString,
    pub sort_high_to_low: SharedString,
}

impl PlaylistFeaturesStrings {
    pub fn delete_playlist_message(&self, name: &str) -> String {
        fill(&self.delete_playlist_message_t, &[name])
    }

    pub fn refresh_updated(&self, name: &str, tracks: usize) -> String {
        fill(&self.refresh_updated_t, &[name, &tracks.to_string()])
    }

    pub fn refresh_not_found(&self, name: &str) -> String {
        fill(&self.refresh_not_found_t, &[name])
    }

    pub fn sync_summary(&self, created: usize, updated: usize, tracks: usize) -> String {
        fill(
            &self.sync_summary_t,
            &[
                &created.to_string(),
                &updated.to_string(),
                &tracks.to_string(),
            ],
        )
    }
}

pub fn playlist_features_strings() -> &'static PlaylistFeaturesStrings {
    &EN
}

static EN: PlaylistFeaturesStrings = PlaylistFeaturesStrings {
    edit_name_and_cover: SharedString::new_static("Edit name & cover…"),
    pin: SharedString::new_static("Pin"),
    unpin: SharedString::new_static("Unpin"),
    move_to_group: SharedString::new_static("Move to group"),
    remove_from_group: SharedString::new_static("Remove from group"),
    new_group: SharedString::new_static("New group…"),
    refresh: SharedString::new_static("Refresh"),
    delete: SharedString::new_static("Delete"),
    edit_dialog_title: SharedString::new_static("Edit playlist"),
    name_label: SharedString::new_static("Name"),
    file_playlist_name_note: SharedString::new_static(
        "Playlist files (.m3u, .pls) keep their filename on disk.",
    ),
    cover_label: SharedString::new_static("Cover"),
    choose_image: SharedString::new_static("Choose image…"),
    use_auto_cover: SharedString::new_static("Use auto cover"),
    cover_failed_title: SharedString::new_static("Could not load cover image"),
    cover_unreadable: SharedString::new_static("Failed to read the selected file."),
    cover_bad_format: SharedString::new_static("Choose a JPEG, PNG, or WebP image."),
    cover_save_failed: SharedString::new_static("Failed to save the selected cover image."),
    save: SharedString::new_static("Save"),
    new_group_tooltip: SharedString::new_static("New playlist group"),
    new_group_title: SharedString::new_static("New playlist group"),
    rename_group: SharedString::new_static("Rename group…"),
    rename_group_title: SharedString::new_static("Rename group"),
    delete_group: SharedString::new_static("Delete group"),
    delete_group_title: SharedString::new_static("Delete group?"),
    delete_group_message: SharedString::new_static(
        "Playlists in this group will be ungrouped, not deleted.",
    ),
    group_name_placeholder: SharedString::new_static("Group name"),
    delete_playlist_title: SharedString::new_static("Delete playlist?"),
    delete_playlist_message_t: SharedString::new_static(
        "Remove \"{}\" from your library? The audio files will stay untouched.",
    ),
    refresh_title: SharedString::new_static("Playlist refreshed"),
    refresh_updated_t: SharedString::new_static("Updated \"{}\" ({} tracks)."),
    refresh_not_found_t: SharedString::new_static(
        "No matching remote playlist was found for \"{}\".",
    ),
    refresh_failed_title: SharedString::new_static("Could not refresh playlist"),
    settings_title: SharedString::new_static("Playlist auto-tracking"),
    auto_track_label: SharedString::new_static("Auto-track & update playlists"),
    auto_track_desc: SharedString::new_static(
        "Periodically check selected sources and update tracked playlists with new or removed songs.",
    ),
    interval_label: SharedString::new_static("Check interval"),
    interval_desc: SharedString::new_static(
        "How often Pawse checks selected sources for playlist updates in the background.",
    ),
    interval_15m: SharedString::new_static("15 min"),
    interval_30m: SharedString::new_static("30 min"),
    interval_1h: SharedString::new_static("1 hour"),
    interval_6h: SharedString::new_static("6 hours"),
    scope_label: SharedString::new_static("Playlists to track"),
    scope_desc: SharedString::new_static(
        "Track only your own playlists, or include shared and public playlists from the source.",
    ),
    scope_mine: SharedString::new_static("My playlists"),
    scope_all: SharedString::new_static("All playlists"),
    sources_label: SharedString::new_static("Import sources"),
    sources_desc: SharedString::new_static(
        "Choose which connected sources (Jellyfin, Subsonic, Spotify, YouTube Music) to track.",
    ),
    no_sources_hint: SharedString::new_static(
        "Connect a Jellyfin, Subsonic, Spotify, or YouTube Music source above to enable playlist auto-tracking.",
    ),
    sync_now: SharedString::new_static("Sync playlists now"),
    sync_now_desc: SharedString::new_static(
        "Refresh catalogs and update tracked playlists from all selected sources right away.",
    ),
    sync_title: SharedString::new_static("Playlists synced"),
    sync_summary_t: SharedString::new_static("Created: {} · Updated: {} · Tracks: {}"),
    sync_up_to_date: SharedString::new_static("Tracked playlists are already up to date."),
    sync_failed_title: SharedString::new_static("Could not sync playlists"),
    sort_date_added: SharedString::new_static("Date added"),
    sort_track_number: SharedString::new_static("Track #"),
    sort_ascending: SharedString::new_static("Ascending"),
    sort_descending: SharedString::new_static("Descending"),
    sort_shortest_first: SharedString::new_static("Shortest first"),
    sort_longest_first: SharedString::new_static("Longest first"),
    sort_low_to_high: SharedString::new_static("Low to high"),
    sort_high_to_low: SharedString::new_static("High to low"),
};
