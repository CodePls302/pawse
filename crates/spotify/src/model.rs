use serde::Deserialize;
use server_http::lenient;

use crate::{Playlist, Track};

#[derive(Debug, Default, Deserialize)]
#[serde(bound = "T: for<'a> Deserialize<'a>")]
pub(crate) struct Page<T> {
    #[serde(default = "Vec::new", deserialize_with = "lenient::list")]
    pub items: Vec<T>,
    #[serde(default, deserialize_with = "lenient::opt_text")]
    pub next: Option<String>,
    #[serde(default, deserialize_with = "lenient::number")]
    pub total: Option<u64>,
    #[serde(default, deserialize_with = "lenient::number")]
    pub limit: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct Named {
    #[serde(default, deserialize_with = "lenient::text")]
    pub name: String,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct Image {
    #[serde(default, deserialize_with = "lenient::opt_id")]
    pub url: Option<String>,
    #[serde(default, deserialize_with = "lenient::number")]
    pub width: Option<u64>,
    #[serde(default, deserialize_with = "lenient::number")]
    pub height: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ExternalIds {
    #[serde(default, deserialize_with = "lenient::opt_id")]
    pub isrc: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct Album {
    #[serde(default, deserialize_with = "lenient::opt_id")]
    pub id: Option<String>,
    #[serde(default, deserialize_with = "lenient::opt_text")]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "lenient::list")]
    pub images: Vec<Image>,
    #[serde(default, deserialize_with = "lenient::opt_text")]
    pub release_date: Option<String>,
    #[serde(default, deserialize_with = "lenient::list")]
    pub artists: Vec<Named>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct RawTrack {
    #[serde(default, deserialize_with = "lenient::opt_id")]
    pub id: Option<String>,
    #[serde(default, deserialize_with = "lenient::text")]
    pub name: String,
    #[serde(default, rename = "type", deserialize_with = "lenient::opt_text")]
    pub kind: Option<String>,
    #[serde(default, deserialize_with = "lenient::boolean")]
    pub is_local: bool,
    #[serde(default, deserialize_with = "lenient::list")]
    pub artists: Vec<Named>,
    #[serde(default, deserialize_with = "lenient::object")]
    pub album: Option<Album>,
    #[serde(default, deserialize_with = "lenient::number")]
    pub duration_ms: Option<u64>,
    #[serde(default, deserialize_with = "lenient::number")]
    pub track_number: Option<u32>,
    #[serde(default, deserialize_with = "lenient::number")]
    pub disc_number: Option<u32>,
    #[serde(default, deserialize_with = "lenient::object")]
    pub external_ids: ExternalIds,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct SavedTrack {
    #[serde(default, deserialize_with = "lenient::object")]
    pub track: Option<RawTrack>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct PlaylistEntry {
    #[serde(default, deserialize_with = "lenient::object")]
    pub item: Option<RawTrack>,
    #[serde(default, deserialize_with = "lenient::object")]
    pub track: Option<RawTrack>,
    #[serde(default, deserialize_with = "lenient::boolean")]
    pub is_local: bool,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct SavedAlbum {
    #[serde(default, deserialize_with = "lenient::object")]
    pub album: Option<FullAlbum>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct FullAlbum {
    #[serde(flatten)]
    pub album: Album,
    #[serde(default, deserialize_with = "lenient::object")]
    pub tracks: Option<Page<RawTrack>>,
}

#[derive(Debug, Default, Deserialize)]
struct Owner {
    #[serde(default, deserialize_with = "lenient::opt_id")]
    id: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct RawPlaylist {
    #[serde(default, deserialize_with = "lenient::opt_id")]
    id: Option<String>,
    #[serde(default, deserialize_with = "lenient::text")]
    name: String,
    #[serde(default, deserialize_with = "lenient::object")]
    owner: Option<Owner>,
    #[serde(default, deserialize_with = "lenient::boolean")]
    collaborative: bool,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct Me {
    #[serde(default, deserialize_with = "lenient::opt_id")]
    pub id: Option<String>,
    #[serde(default, deserialize_with = "lenient::opt_text")]
    pub display_name: Option<String>,
}

impl RawPlaylist {
    pub fn into_playlist(self) -> Option<Playlist> {
        Some(Playlist {
            id: self.id?,
            name: self.name,
            owner_id: self.owner.and_then(|owner| owner.id),
            collaborative: self.collaborative,
        })
    }
}

impl PlaylistEntry {
    pub fn into_track(self) -> Option<Track> {
        if self.is_local {
            return None;
        }
        self.item.or(self.track)?.into_track(None)
    }
}

impl RawTrack {
    pub fn into_track(self, album: Option<&Album>) -> Option<Track> {
        if self.is_local || self.kind.as_deref().is_some_and(|kind| kind != "track") {
            return None;
        }
        let id = self.id?;
        let album = self.album.as_ref().or(album);
        Some(Track {
            id,
            name: self.name,
            artists: names(&self.artists),
            album: album.and_then(|a| a.name.clone()).filter(|n| !n.is_empty()),
            album_id: album.and_then(|a| a.id.clone()),
            album_artists: album.map(|a| names(&a.artists)).unwrap_or_default(),
            image_url: album.and_then(|a| largest_image(&a.images)),
            duration_ms: self.duration_ms,
            track_number: self.track_number,
            disc_number: self.disc_number,
            year: album.and_then(|a| a.release_date.as_deref()).and_then(year),
            isrc: self.external_ids.isrc,
        })
    }
}

impl SavedAlbum {
    pub fn into_parts(self) -> Option<(Album, Vec<RawTrack>, Option<String>)> {
        let full = self.album?;
        let (tracks, next) = full
            .tracks
            .map(|page| (page.items, page.next))
            .unwrap_or_default();
        Some((full.album, tracks, next))
    }
}

fn names(named: &[Named]) -> Vec<String> {
    named
        .iter()
        .map(|n| n.name.trim())
        .filter(|n| !n.is_empty())
        .map(str::to_string)
        .collect()
}

pub(crate) fn largest_image(images: &[Image]) -> Option<String> {
    let mut best: Option<(&str, u64)> = None;
    for image in images {
        let Some(url) = image.url.as_deref() else {
            continue;
        };
        let area = image.width.unwrap_or(0) * image.height.unwrap_or(0);
        if best.is_none_or(|(_, top)| area > top) {
            best = Some((url, area));
        }
    }
    best.map(|(url, _)| url.to_string())
}

pub(crate) fn year(release_date: &str) -> Option<i32> {
    let head = release_date.trim().get(..4)?;
    if !head.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    head.parse().ok().filter(|year| *year > 0)
}
