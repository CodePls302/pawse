# online

What the desktop and the Android app both do with servers and services: the accounts, one
interface over the server protocols, the sync, the network cache, and what scrobbling and
imports need. GPUI-free; every call that waits for a network blocks, so both apps run it
aside.

Not here: the protocols themselves (`subsonic`, `jellyfin`, `dlna`, `torrent`, `spotify`,
`youtube_music`, each with its `doc.md`); the scrobble engine (`scrobble/src/doc.md`); when
something is asked for, and how it is shown (`pawse/src/doc.md`,
`pawse_android/src/doc.md`). The rules of the sync, imports, cache filling, album moves,
artist info, web lyrics and server targets are in `pawse/src/doc.md`, under the headings that
name this crate: that is where they were settled, and both apps follow them.

## Files

- `accounts.rs` — what a configured server or service is (`SubsonicServer`, `ScrobbleSettings`,
  …), in the JSON of the desktop's settings; passwords and tokens go through `secret_store`.
- `servers/`, `remote_media/` — see their own `doc.md`.
- `connect.rs` — checking a sign-in before it becomes an account; the torrent host; a
  Spotify sign-in from the browser's answer; which YouTube account a cookie stands for.
- `sync.rs` — `ServerSync`: which servers are syncing or queued, retries, playlist tracking,
  everything told as `SyncEvent`. `remote_sync.rs` — one server's listing and covers, playlist
  and star import.
- `fill.rs` — what saving an album into the cache takes, and what fits. `export.rs` — names,
  cue sheet and placing of an album that moves to a music folder.
- `lyrics_fetch.rs` — `LyricsAccess`: web lyrics looked up, stored and forgotten.
  `artists.rs` — one step of the artist indexing, and the card's lines. `headphones.rs` —
  AutoEq profiles, kept once fetched.
- `scrobbling.rs` — what a play or a like becomes and who gets it; `scrobble_store.rs`,
  `server_scrobble.rs` — the library as the scrobbler's store, a server as its target;
  `loved.rs` — loved tracks from a service, matched with the library.
- `cast_media.rs` — a track as something a Chromecast or DLNA device can fetch; its rules are in
  `pawse/src/cast/doc.md`.
- `paths.rs` — the data and cache folders. The desktop's come from `dirs`; Android calls
  `paths::set` first.

## Rules

- The app says where a sync's news go (`SyncEvent`), and may not assume a thread.
- `yt-dlp` is a default feature. Without it (Android) there is no installer, no
  subprocess and no browser import, and a song InnerTube does not hand out ends in
  `youtube_music::NO_DIRECT_STREAM`.
- `ServerSync::keeping_unreachable`: a server that does not answer keeps its tracks listed.
  Android wants that, because its network comes and goes and saved tracks play without it; the
  desktop marks them unavailable.
