use std::collections::HashSet;

use music_library::RemoteSong;

use super::{
    PlaylistScope, RemoteError, RemotePlaylist, ServerClient, map_bounded, real_album, real_artist,
};

pub const SUFFIX: &str = "m4a";
pub const CONTENT_TYPE: &str = "audio/mp4";
const SYNC_WORKERS: usize = 4;

pub struct YouTubeMusic(youtube_music::Client);

impl YouTubeMusic {
    pub fn new(config: &youtube_music::Config) -> Self {
        Self(youtube_music::Client::new(config))
    }
}

pub fn error(error: youtube_music::Error) -> RemoteError {
    match error {
        youtube_music::Error::Auth => RemoteError::Auth,
        youtube_music::Error::Transient(message) => RemoteError::Unreachable(message),
        youtube_music::Error::NotFound(message) => RemoteError::NotFound(message),
        youtube_music::Error::Server(message) => RemoteError::Other(message),
    }
}

pub fn fetch_range(
    video_id: &str,
    jar: &youtube_music::Jar,
    start: u64,
    end: Option<u64>,
) -> Result<server_http::RangeBody, RemoteError> {
    youtube_music::streams()
        .fetch_range(video_id, jar, start, end)
        .map_err(error)
}

impl ServerClient for YouTubeMusic {
    fn ping(&self) -> Result<(), RemoteError> {
        self.0.ping().map_err(error)
    }

    fn songs(&self) -> Result<Vec<RemoteSong>, RemoteError> {
        let (liked, library, playlists) = std::thread::scope(|scope| {
            let liked = scope.spawn(|| self.0.liked_songs().map_err(error));
            let library = scope.spawn(|| self.0.library_songs().map_err(error));
            let playlists = self.0.library_playlists().map_err(error);
            (
                liked.join().unwrap_or_else(|_| {
                    Err(RemoteError::Other("liked songs worker panicked".into()))
                }),
                library.join().unwrap_or_else(|_| {
                    Err(RemoteError::Other("library songs worker panicked".into()))
                }),
                playlists,
            )
        });
        let liked = liked?;
        let library = library?;
        let playlists = playlists?;
        let playlist_tracks = map_bounded(&playlists, SYNC_WORKERS, |playlist| {
            match self.0.playlist_tracks(&playlist.id) {
                Ok(tracks) => Ok(Some(tracks)),
                Err(youtube_music::Error::NotFound(message)) => {
                    log::info!("ytmusic: playlist {} is gone: {message}", playlist.id);
                    Ok(None)
                }
                Err(e) => Err(error(e)),
            }
        })?;
        let mut seen = HashSet::new();
        let mut songs = Vec::new();
        let mut keep = |tracks: Vec<youtube_music::Track>| {
            for track in tracks {
                if seen.insert(track.video_id.clone()) {
                    songs.push(song(track));
                }
            }
        };
        keep(liked);
        keep(library);
        for tracks in playlist_tracks.into_iter().flatten() {
            keep(tracks);
        }
        Ok(songs)
    }

    fn favorite_keys(&self) -> Result<Vec<String>, RemoteError> {
        Ok(self
            .0
            .liked_songs()
            .map_err(error)?
            .into_iter()
            .map(|track| track.video_id)
            .collect())
    }

    fn cover_art(&self, key: &str, max_size: u32) -> Result<Vec<u8>, RemoteError> {
        self.0.cover(key, max_size).map_err(error)
    }

    fn fetch_range(
        &self,
        key: &str,
        start: u64,
        end: Option<u64>,
    ) -> Result<server_http::RangeBody, RemoteError> {
        fetch_range(key, self.0.jar(), start, end)
    }

    fn set_favorite(&self, key: &str, favorite: bool) -> Result<(), RemoteError> {
        self.0.set_liked(key, favorite).map_err(error)
    }

    fn playlists(&self, _scope: PlaylistScope) -> Result<Vec<RemotePlaylist>, RemoteError> {
        let listed = self.0.library_playlists().map_err(error)?;
        let fetched = map_bounded(&listed, SYNC_WORKERS, |playlist| {
            match self.0.playlist_tracks(&playlist.id) {
                Ok(tracks) => Ok(Some(RemotePlaylist {
                    id: playlist.id.clone(),
                    name: playlist.title.clone(),
                    keys: tracks.into_iter().map(|track| track.video_id).collect(),
                })),
                Err(youtube_music::Error::NotFound(message)) => {
                    log::info!("ytmusic: playlist {} is gone: {message}", playlist.id);
                    Ok(None)
                }
                Err(e) => Err(error(e)),
            }
        })?;
        Ok(fetched.into_iter().flatten().collect())
    }

    fn playlist_tracks(&self, playlist_id: &str) -> Result<Vec<String>, RemoteError> {
        Ok(self
            .0
            .playlist_tracks(playlist_id)
            .map_err(error)?
            .into_iter()
            .map(|track| track.video_id)
            .collect())
    }
}

fn song(track: youtube_music::Track) -> RemoteSong {
    let artists: Vec<String> = track
        .artists
        .into_iter()
        .filter_map(|name| real_artist(Some(name)))
        .collect();
    RemoteSong {
        key: track.video_id,
        title: track.title,
        artist: artists.first().cloned(),
        artist_aliases: artists.iter().skip(1).cloned().collect(),
        album: real_album(track.album),
        album_artist: None,
        track_number: None,
        disc_number: None,
        year: None,
        genre: None,
        duration_ms: track.duration_ms.and_then(|ms| i64::try_from(ms).ok()),
        size: None,
        suffix: Some(SUFFIX.to_string()),
        content_type: Some(CONTENT_TYPE.to_string()),
        bitrate_kbps: None,
        cover_key: track.thumbnail,
        cover_hash: None,
        start_offset_ms: None,
        gain_db: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_track_becomes_a_streamable_m4a_song() {
        let song = song(youtube_music::Track {
            video_id: "4D7u5KF7SP8".into(),
            title: "Get Lucky".into(),
            artists: vec!["Daft Punk".into(), "Pharrell Williams".into()],
            album: Some("Random Access Memories".into()),
            album_id: Some("MPREb_1".into()),
            duration_ms: Some(370_000),
            thumbnail: Some("https://lh3.googleusercontent.com/x=w120-h120".into()),
        });
        assert_eq!(song.key, "4D7u5KF7SP8");
        assert_eq!(song.artist.as_deref(), Some("Daft Punk"));
        assert_eq!(song.artist_aliases, vec!["Pharrell Williams"]);
        assert_eq!(song.suffix.as_deref(), Some("m4a"));
        assert_eq!(song.duration_ms, Some(370_000));
        assert!(audio_decoder::can_stream(song.suffix.as_deref().unwrap()));
    }
}
