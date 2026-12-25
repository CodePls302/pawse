//! Playlists that came from somewhere else, copied into the library's own.

use std::collections::HashMap;

use music_library::LibraryRepository;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlaylistImport {
    pub playlists: usize,
    pub added: usize,
    pub found: usize,
    pub total: usize,
}

pub struct FoundPlaylist {
    pub name: String,
    pub items: Vec<i64>,
    pub found: usize,
    pub total: usize,
    pub remote: Option<(i64, String)>,
}

pub fn copy_into_playlists(
    repo: &dyn LibraryRepository,
    found: Vec<FoundPlaylist>,
) -> music_library::Result<(PlaylistImport, Vec<i64>)> {
    let mut local: HashMap<String, (i64, bool)> = HashMap::new();
    for playlist in repo.playlists()? {
        if playlist.file_path.is_none() {
            local
                .entry(playlist.name)
                .or_insert((playlist.id, playlist.source_id.is_some()));
        }
    }
    let mut report = PlaylistImport::default();
    let mut touched = Vec::new();
    for playlist in found {
        report.total += playlist.total;
        report.found += playlist.found;
        let name = playlist.name.trim();
        if playlist.items.is_empty() || name.is_empty() {
            continue;
        }
        let existing_remote = match &playlist.remote {
            Some((source_id, remote_id)) => repo.find_playlist_by_remote(*source_id, remote_id)?,
            None => None,
        };
        let (id, created, linked) = match existing_remote {
            Some(summary) => (summary.id, false, true),
            None => match local.get(name) {
                Some(&(id, linked)) => (id, false, linked),
                None => {
                    let id = repo.create_playlist(name)?;
                    local.insert(name.to_string(), (id, playlist.remote.is_some()));
                    (id, true, false)
                }
            },
        };
        if !linked && let Some((source_id, remote_id)) = &playlist.remote {
            repo.link_playlist_remote(id, *source_id, remote_id)?;
            if let Some(entry) = local.get_mut(name) {
                entry.1 = true;
            }
        }
        let added = repo.add_tracks_to_playlist(id, &playlist.items)?;
        report.added += added;
        if (created || added > 0) && !touched.contains(&id) {
            touched.push(id);
        }
    }
    report.playlists = touched.len();
    Ok((report, touched))
}
