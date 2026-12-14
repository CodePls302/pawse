# spotify

A blocking client for the Spotify Web API that reads the user's library (Liked Songs, playlists,
saved albums) and toggles Liked Songs. No audio comes from Spotify: the app matches the listed
tracks against other sources. It knows nothing about the library database.

Not here: `Track` → the app's song type, matching, the settings UI; agent, lenient JSON and
`redact` (`server_http/src/doc.md`); sealing secrets (`secret_store`).

## Files

- `lib.rs` — `Config`, `Error`, `Account`, `Client`, `Track`, `Playlist`, `save_account`,
  `forget`, the image host check.
- `auth.rs` — `begin_login` / `PendingLogin`: PKCE, the loopback callback listener, the code
  exchange.
- `session.rs` — the token file and the process-wide session registry (refresh, rotation).
- `http.rs` — endpoints, 429 retries, status → `Error`, the token endpoint, percent-coding.
- `model.rs` — tolerant JSON shapes and their conversion to `Track` / `Playlist`.
- `tests.rs` — parsing fixtures, PKCE, the callback listener, the token file; no network.

## Sign-in

- The user creates their own app on the dashboard (`DASHBOARD_URL`, Development Mode), adds
  `REDIRECT_URI` and their account under User Management, and pastes the Client ID. There is no
  client secret: Authorization Code with PKCE (S256, 64 random bytes as the verifier, a random
  `state`).
- Loopback redirects must use the literal `127.0.0.1` (`localhost` is refused by Spotify), so
  the port is fixed: `REDIRECT_PORT` 43819. `begin_login` binds it before the browser opens, so a
  port conflict is an immediate `Server` error.
- `finish` polls the listener every 100 ms until the timeout or `cancelled()`. Other paths
  (favicon) get a 404 and the wait goes on; a `/callback` with a foreign `state` fails the login;
  `error=access_denied` is `Auth`. The code is exchanged and `/v1/me` read *before* the browser
  gets its page, so the tab shows the real outcome.
- `save_account` writes the token file under the same session lock a refresh holds, so a
  refresh in flight can never overwrite a new sign-in; the caller keeps `Account::user_id`
  in its `Config`. Call it off the UI thread: it may wait for that refresh.
- The sign-in listener reads each browser request for at most 2 s and never past the
  sign-in deadline; cancelling is checked again before the code is exchanged.
- A reply body cut off mid-read is `Transient`; only a body that parses wrongly is `Server`.

## Tokens and sessions

- Token file: JSON with `client_id`, `user_id`, `expires_at` (unix seconds) and the refresh and
  access tokens sealed by `secret_store::serde_string`. Written via `<file>.tmp` + rename (0600
  on Unix), parent directories created.
- Refresh tokens may rotate, and a refresh with a superseded one fails, so every `Client` for a
  token file shares one `Session` from a process-wide registry, and refreshing is serialized by
  its mutex. A rotated refresh token is written to disk at once.
- The access token is refreshed when missing or within 60 s of expiry, and once more after a
  401 (only if no other thread refreshed it meanwhile). A 400/401 from the token endpoint
  (`invalid_grant`, revoked or expired refresh token, wrong client id) is `Auth`.
- `Auth` also covers a missing or unreadable token file and a token file or `/v1/me` for
  another account than `Config::user_id`.
- `forget` drops the registry entry, marks the session dead for clients still holding it and
  deletes the file.

## Endpoints

- `GET /v1/me` — `ping` and the sign-in. A 403 there usually means the account is not on the
  app's User Management list.
- `GET /v1/me/tracks?limit=50` — Liked Songs.
- `GET /v1/me/playlists?limit=50` — playlists the user follows or owns.
- `GET /v1/playlists/{id}/items?limit=100` — `/tracks` is gone. The track is under `item`
  (`track` is the deprecated key, read as a fallback). Only playlists the user owns or
  collaborates on are readable: others give 403 → `Forbidden`, so the caller skips them;
  Spotify's editorial playlists give 404 → `NotFound`. Repeats and server order are kept.
- `GET /v1/me/albums?limit=50` — each album embeds the first page of its tracks; `album.tracks.next`
  is followed. Simplified tracks have no album object, so the album's name, id, artists, image
  and year are filled in.
- `PUT` / `DELETE /v1/me/library?uris=spotify:track:{id}` — `/me/tracks` writes are gone; needs
  `user-library-modify`. Up to 40 comma-separated URIs per call; `set_saved` sends one.

## HTTP

- `server_http::Transport`, `Authorization: Bearer` on API calls only, never on image downloads.
- 429: sleep `Retry-After` (default 5 s, capped at 30 s) through a per-session shared
  `RateGate` so concurrent workers pause together instead of hammering Spotify; at most 4
  attempts in all, then `Transient`. Transport errors and 5xx are `Transient`; 403 `Forbidden`;
  404 `NotFound`; the rest `Server` with Spotify's short error message, redacted.
- Paging fetches remaining offset pages with bounded concurrency (4 workers, preserving exact
  order) when the first page reports `total`, `limit`, and an `offset=` `next` link under
  `https://api.spotify.com/`; otherwise it follows `next` sequentially. Any foreign link, or
  more than 10 000 pages, fails the listing rather than returning part of it. Multi-page saved
  albums also fetch their extra pages concurrently (4 workers).
- `image` downloads only `https://i.scdn.co/…` or `https://*.spotifycdn.com/…`, capped at 16 MiB.

## Parsing

- Every field is lenient. Skipped: null items, `is_local` tracks (no id), episodes and other
  non-`track` types, tracks with a missing or empty id, playlists without an id.
- `image_url` is the album image with the largest area (the first one when none has a size).
  `year` is the first four digits of `release_date` (`0000` is no year). `popularity` is gone
  from the API and not read.

## Not implemented

Playback, audio, editing playlists, following artists, the 40-URI batching of library writes.
