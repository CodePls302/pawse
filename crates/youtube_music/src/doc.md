# youtube_music

A blocking client for YouTube Music: the user's library through the web player's own API
(InnerTube, client `WEB_REMIX`), and audio resolved directly through InnerTube's `VISIONOS`
player client with yt-dlp as an automatic fallback (and browser cookie importer). Nothing
here is an official API; both ends change without notice, so parsing is lenient and yt-dlp
is kept up to date when installed.

Not here: how tracks become library songs and how Spotify borrows the audio
(`online/src/servers/doc.md`).

## Files

- `lib.rs` — `Config`, `Error`, `Track` / `Playlist` / `Account`, `Client` (InnerTube calls,
  paging, likes, covers), `client_version`, `cover_url`.
- `parse.rs` — renderer JSON → tracks, playlists, the account, continuation tokens.
- `cookies.rs` — `Jar`: parsing a pasted header or a Netscape file (YouTube cookies only),
  the `SAPISIDHASH` authorization, the Netscape file handed to yt-dlp.
- `ytdlp.rs` — `Tool`: installing, updating and running yt-dlp, importing a browser's
  sign-in, `Browser`.
- `fallback.rs` — resolving through yt-dlp. It and `ytdlp.rs` are behind the default feature
  `yt-dlp`; without it (Android) a video InnerTube refuses ends in `NO_DIRECT_STREAM`.
- `streams.rs` — `Streams` / `streams()`: resolving a video to an audio URL, caching it, and
  serving byte ranges.
- `fixtures/` — trimmed real responses (a song search, a playlist page and its
  continuation), fetched signed out.

## Signing in

- The sign-in is the browser's cookies. `Jar` keeps cookies of `youtube.com` and its
  subdomains only; `signed_in` means a `SAPISID` (or `__Secure-1P/3PAPISID`) is present.
- Requests carry `Cookie`, `X-Goog-AuthUser` (multi-login slot index, `0` by default),
  optional `X-Goog-PageId` + `context.user.onBehalfOfUser` (for Brand Accounts),
  `Origin`/`X-Origin`, and `Authorization: SAPISIDHASH <ts>_<sha1(ts SAPISID origin)>` (plus
  the 1P/3P variants when those cookies exist).
- `Client::accounts` requests the full `WEB` channel switcher from `account/accounts_list`.
  It reads both `accountItem` and `accountItemRenderer` entries, including the Google
  email from each section when available. If no additional session is listed, it tries
  the same-origin browser switcher and checks other Google session indexes, allowing
  one gap. YouTube may expose only the active account.
- Import always asks the user to confirm a choice. Pawse checks the selected account
  against the Music account menu before saving, since a stale session index may
  silently return the primary account.
- `Tool::import_browser_cookies` runs `yt-dlp --cookies-from-browser <b> --cookies <file>`
  against a URL it cannot handle: yt-dlp loads the browser's cookies, fails without any
  network request, and still writes its jar on exit. The file holds every site's cookies, so
  it is read, filtered to YouTube and deleted at once. Chrome-family browsers on macOS ask
  for the keychain; Safari needs Full Disk Access.
- A response whose tracking params say `logged_in = 0` is `Error::Auth`; so is any
  signed-in call with a jar that has no SAPISID.

## Library calls

- `clientVersion` is `1.<today, UTC>.01.00`, as the web player sends.
- Liked songs = browse `VLLM`; library songs = `FEmusic_liked_videos`; library playlists =
  `FEmusic_liked_playlists` (Liked Music `LM` and Episodes for later `SE` are dropped);
  a playlist = `VL<id>`. Search uses the Songs filter (`search_songs`) or none (`search`).
- Tracks are read from the first track list found, in this order: `musicPlaylistShelfRenderer`,
  a continuation's `appendContinuationItemsAction`, the legacy `continuationContents`, then
  `musicShelfRenderer`. Only that list's own continuation is followed, so an owned playlist's
  "suggestions" shelf never joins it. New continuations are posted as `{continuation}`;
  legacy ones as `?ctoken=…&continuation=…&type=next`. A listing is all or nothing: a
  continuation with no list, signed out (when the jar is signed in), with a repeated token or
  past 500 pages fails as `Transient`, so a sync never sees a partial list and retires songs.
- A row is a track when it has an 11-character video id (`playlistItemData`, the title's
  `watchEndpoint`, or the play overlay). Artists are runs linking to an artist or user
  channel; the album is the run linking to an album page; the length is the first `m:ss`
  text. When no artist is linked, the first plain ` • ` group that is not a kind label
  ("Song", "Video"…) or play/view count is split on `,` and `&`.
- Covers: only `lh3`/`yt3.googleusercontent.com`, `yt3.ggpht.com` and `i.ytimg.com`; the
  googleusercontent size suffix is replaced with `=w<n>-h<n>-l90-rj` (60…1200).

## Audio

- **Direct fast path (primary):** `Streams::resolve` first calls InnerTube's `/youtubei/v1/player`
  directly as the `VISIONOS` client (client id `101`) using a cached per-account visitor
  session bootstrapped once from `https://www.youtube.com/` (`VISITOR_DATA` + cookies, TTL
  30 min, pre-warmed at app startup via `prepare_for`). When signed in, requests include the
  user's cookies and `SAPISIDHASH` authorization so YouTube Premium accounts receive 256 kbps
  AAC (`itag 141`), falling back to `itag 140` / highest-bitrate direct `audio/mp4`. Direct
  streams have no ad warm-up wait (`available_at = None`) and start in ~0.15–0.3 s without
  spawning a subprocess. On a 403 from a direct stream, the cached visitor session is
  invalidated and the stream falls back to yt-dlp without sleeping.
- **yt-dlp fallback & browser cookie import:** yt-dlp lives in
  `<data>/pawse/tools/yt-dlp/<version>/` with `current` naming the version. It is installed
  lazily on first browser import or fallback (not downloaded eagerly on startup). The build is
  the unpacked one (`yt-dlp_macos.zip`, `yt-dlp_linux.zip`, `yt-dlp_win.zip`…): the one-file
  builds unpack themselves on every run and take seconds to start. The latest tag is read from
  GitHub's `releases/latest` redirect; the archive must match that tag's `SHA2-256SUMS` before
  it is unpacked. Once installed, a day after the last check (`checked`), a new version is
  installed in the background; a failed yt-dlp resolve also asks for a check. If the download
  fails, a `yt-dlp` on `PATH` (or Homebrew's) is used instead, and the download is not retried
  for an hour. An update keeps the version it replaces (a running yt-dlp may still use it) and
  removes older ones. Without an app data folder, only a system yt-dlp is used and nothing is
  installed.
- Cookie files handed to yt-dlp (a sign-in for one resolve, a browser import) are created
  `0600` in `<yt-dlp>/private/` (`0700`), removed when done, and any left by a crash are
  removed the first time the folder is used.
- yt-dlp runs with `--ignore-config`, `--extractor-args youtube:skip=hls`, and `--js-runtimes`
  set to the first of deno, node or bun it finds (on `PATH`, Homebrew, `~/.deno/bin`,
  `~/.bun/bin`, `~/.volta/bin`).
- Resolve: `-f 141/140/bestaudio[ext=m4a] -J`; anything but `m4a` is refused, since the
  app labels every song `m4a`. Signed-in first, then signed out if that fails for any reason
  other than the video being gone. The URL is cached per video and account (a hash of the
  sign-in cookie, never the cookie) until 10 minutes before its `expire`, at most 256
  entries (only idle ones are evicted), one resolve at a time per entry. A rejected URL is
  re-resolved only if no other request has already replaced it.
- When yt-dlp returns a URL with `available_at` (for example from a TV client ad delay),
  `fetch_range` waits until `available_at` (at most 20 s) and retries a 403 with short backoff
  before re-resolving. Streams without `available_at` re-resolve immediately on 403.
- Range answers: 2xx → `RangeBody`; 403 → retried or re-resolved as above; 404/410 → re-resolve
  once; 408/429, 5xx and transport errors → `Transient` (InnerTube calls too).
- Error mapping of yt-dlp's last `ERROR:` line: unavailable/private/removed/blocked →
  `NotFound`; network failures → `Transient`; anything else (bot checks, format errors) →
  `Server`. The line shown has addresses removed and is cut to 240 characters.
- `Jar`, `Config` and `Stream` print no cookies or URLs in `Debug`.
