# pawse_android

The native half of the Android app: library, decoding, queue and gapless playback behind a
small JNI surface, built as `libpawse.so`. The Java half in `android/` draws the views and
owns what only Android can give: the audio output, media session, permissions and MediaStore.

It is a separate front end because GPUI has no Android backend. Everything below the UI is
the desktop's: `music_library`, `music_indexer`, `audio_decoder`, `dsd`, `loudness`,
`equalizer`, `spectrum`, `lyrics`, `tag_writer`, `track_analysis`, and the parts of the desktop
app that need no window: `app_core` (rules and maths), `look` (themes, spectrum painting),
`online` (servers, cache, sync, scrobbling), `cast` (network devices), `similar_tracks`,
`chord_notes`, `cover_art_3d`, `library_access` and `pawse_remote` (the web remote),
`release_feed` (updates) and `i18n` (texts). A feature both apps have belongs there, not here. `audio_engine` is not used,
it depends on GPUI and on an output that pulls; this player is pulled from by one Java thread
instead.

What the app has and what is still missing against the desktop: `.docs/android-parity.md`.

## Files

Rust:
- `jni.rs` — every exported function, the process-wide `App`, the logcat logger. The only
  file with unsafe code; the rest of the crate denies it.
- `app.rs` — `App`: library, player and settings together, and `look`, the colours and the
  spectrum in force.
- `commands.rs` — what is asked for once in a while, by name and with JSON both ways
  (`Native.call("playlist.merge", …)`). A new feature starts as a command; only what runs per
  row or frame gets a function in `jni.rs`.
- `prefs.rs` — the settings, one JSON file with the desktop's keys. Unknown keys are kept, so
  an older version or a later stage's server accounts lose nothing.
- `player.rs` — `Player`: decode, gain and equalizer into the output's buffer, what follows
  what, the crossfade, the spectrum tap. `queue.rs` — order, shuffle, repeat, what was queued
  by hand, saving. `timeline.rs` — which track and position the playback head is at.
  `stream.rs` — one file as stereo `f32`. `timer.rs` — the sleep timer.
- `network.rs` — `Network`: servers, their sync, torrents, lyrics and scrobbling, and what the
  phone says about its connection. `accounts.rs` — the sealed file of accounts. `relay.rs` — a
  track that comes over the network. `jobs.rs` — work that is watched and stopped.
  `events.rs` — what Java is told without asking. `online_commands.rs`,
  `scrobble_commands.rs` — the commands for all of it.
- `casting.rs` — `Casting`: network devices to play on. `similar.rs` — the analysis of the
  library's sound and what the queue does with it; `similar_none.rs` in its place on 32-bit
  phones. `chords.rs` — chords, notes and MIDI files. `web_remote.rs` — `WebRemote`. `updates.rs` —
  finding and fetching a release. `exact.rs` — whether the music leaves the phone unchanged.
- `library.rs` — `Library`: scan, the lists, search, covers. `rows.rs` — a list row and its
  encoding.
- `visual.rs` — everything that moves with the music. `mesh.rs` — `look`'s canvas as one
  triangle buffer for `Canvas.drawVertices`. `art.rs` — the 3D cover for OpenGL ES.

Java, in `android/app/src/main/java/io/github/codepls302/pawse/`:
- `Native` — the declarations. `Row` — the decoder for `rows.rs`. `Json`, `Words` — commands'
  arguments and answers, `i18n` strings by name.
- `Player` — the output and the thread that feeds it, audio focus, commands from the UI, the
  listening history. `PlaybackService` — foreground service, media session, notification.
- `Scanner` — MediaStore to `Native.scan`. `Covers` — bitmap loading and cache. `Files` —
  pickers, import, export, what other apps open or share.
- `Output` — where the samples go: `Phone` (an `AudioTrack`) or `Speaker` (AirPlay). `Outputs` —
  what is plugged into the phone. `Exact` — the way past the mixer to a USB DAC.
- `AnalysisJob` — when the library is analysed. `Models` — asking before a model is fetched.
  `WebRemote` — when the web remote runs, and what its visitors do to the player.
  `Updater` — the look into a downloaded APK, and Android's installer.
- `Online` — the phone's network to `Native.network`, the Wi-Fi lock while a track is on its
  way, and events back to the pages. `Keys` — the key that seals the accounts.
- `MainActivity` — the window, page stack, tabs, mini player, keyboard. `Page` and its
  subclasses — one screen each: `ListPage` for every list, `NowPlayingPage`, `LyricsPage`,
  `SettingsPage`, `ToolsPage`, `ServersPage`, `ScrobblePage`, `FindPage` (covers, headphones),
  `PlayOnPage`, `SimilarPage`, `ChordsPage`, … `Menus` — the menus of rows and pages, `Sheet` — one of them
  on screen, `Form` — rows of settings.
- `RowView`, `RowAdapter`, `LyricsView`, `SpectrumView`, `RollView`, `Backdrop` — drawn by hand.
  `ArtView`, `ArtPainter` — the 3D cover, on a thread and an OpenGL ES context of its own. `Motion` —
  the one clock for all that moves, off when none of it is in sight. `Picture` — one buffer
  of `mesh.rs`.
- `Ui`, `Theme`, `Fonts` — building and colouring views. `Settings` — a copy of the
  preferences for the views.

## Rules

- Nothing native runs on the main thread except the cheap reads (`now`, `format`,
  `spectrum`, `row`): the library goes through `Player.load`, playback through the player's
  own thread. That thread opens the library first, and the others wait for it.
- The output runs ahead of the ear by up to two seconds, so "current" has two meanings: the
  queue's position is what is being decoded, `Timeline` says what is audible. UI and session
  only ever show the latter.
- A track that follows at the same sample rate is written straight on (gapless, sample
  exact). At another rate `render` returns `Switch`: Java plays the buffer out, then reopens
  the output at the new rate. An edit that changes what comes next makes the buffer `stale`,
  and it is refilled from the audible position.
- Files above 192 kHz (DSD, 352.8 kHz PCM) are halved until the mixer takes them.
- A track that fades into the next is mixed by `render`; the timeline moves on at the start
  of the fade, like the desktop's.
- No timers while paused or in the background. The feeding thread sleeps until the output's
  buffer is half empty and not at all when paused; the output, file and decoder are released
  30 s after a pause. Progress and spectrum ticks run only while on screen.
- Lists stay on this side behind handles, rows are fetched as they scroll in. A closed or
  invented handle is an empty list.
- A panic must not cross into Java: `with` catches it and returns the type's default. That
  is why the profile unwinds; with `panic = "abort"` one bad file would end the app.
- Without *Read all files* the app sees only what MediaStore calls audio. That leaves out
  `.ape`, `.dsf`, `.dff`, `.cue`, `.mka`, `.caf`, `.mp1`, `.mp2`, folder covers and `.lrc`, and
  Android asks before each change to a file's tags.
- Files the tag reader does not know (Matroska, CAF, ADPCM) are listed under their file name
  if the decoder can play them. The desktop leaves them out.
- A `.lrc` is read when the lyrics page opens, not from the last scan: MediaStore does not say
  when one changes.
- The views ask for texts by name (`Words.tr`). `every_string_the_views_ask_for_exists` reads
  the Java sources and fails on one that is not in `i18n`.
- `Theme` darkens or lightens secondary text until it can be read, and `Backdrop` thickens its
  veil where a cover would swallow the text. The desktop does neither, its text lies on panels.

## Online

- **Where a track comes from.** Player and queue only know library ids. `Library::source`
  turns one into a local file or a `RemoteTrack` with every server that has it; a cached file is a
  local one. `Stream` plays both, and only the relay knows the difference.
- **The relay.** One thread per open remote track downloads through `RemoteMedia` and decodes
  3 s ahead, then sleeps. `render` never waits: with nothing ready it returns `Waiting`, Java
  shows *buffering* and sleeps until the `audio` event. If a server goes away in the middle,
  the next one that has the song goes on at the same place; with none left the relay tries
  again until the network is back. A track the listener just chose gives up after 10 s and says why;
  one that was playing, or was sought in, has 180 s and then pauses with the message.
- **The network.** Java tells the kind of connection (`none`, metered, free), and only while a
  page is open or music plays. A new connection wakes the relay, syncs the servers that were away and
  sends the plays that waited. Nothing polls. Foreground service, wake lock and Wi-Fi lock are held only
  while something plays.
- **Servers that cannot be reached keep their tracks listed**, unlike on the desktop: a phone is
  offline often, and saved tracks play anyway.
- **Torrents** run when switched on, and on metered networks only if `torrents_metered` is on too.
  Otherwise `Engine::stop` leaves the swarms and `Connection::torrents_held` gives the reason,
  so a track says it at once instead of waiting for peers.
- **Accounts** are the desktop's structures in `accounts.json`, in `noBackupFilesDir`, with
  every secret sealed by `secret_store`. Its key is random, wrapped by a key in the Android
  Keystore that never leaves it (`Keys`). `settings.json` holds no account. A new
  secret belongs there, never in the settings (Spotify's tokens have a sealed file beside it); the clients strip addresses of their
  queries (`server_http::redact`) before an error can be logged or shown.
- **Certificates** are checked by Android (`rustls-platform-verifier`), which includes
  authorities the listener installed (`res/xml/network.xml`). There is no way to skip the
  check. Plain `http` works, as on the desktop, and the page says *Not encrypted*. Lyrics,
  covers, artists and AutoEq have fixed public addresses and use the bundled roots. The verifier's
  two Java classes are copied from the crate, because Gradle would only find them in Cargo's registry.
- **Jobs** (`Jobs::run`: a cache fill, an album move, cover search, loved tracks, sign-ins) run on `net_runtime`'s blocking pool, one of a
  name at a time, and stop at the next file. Java shows the running one in the line above
  the player; a tap stops it.
- **Events** are a hint to ask again, with no data worth keeping. One that arrives while the
  app is out of sight sets `MainActivity.missed`, and coming back asks for everything.
- **Moving an album.** Without *Read all files* Android lets the app create audio and
  `.lrc` in `Music/`, but no pictures. Then the cover goes into the files themselves, and an album cut
  by a cue sheet is refused before anything moves.
- **Spotify and YouTube Music** use `youtube_music` without `yt-dlp`: what InnerTube does not
  hand out does not play, and says so. Spotify's sign-in opens the browser and
  listens on a loopback port. YouTube's cookie is pasted, as no Android app can
  read a browser's.
- **The CSV log** is written into the app's folder and exported through the save dialog.

## Playing elsewhere

- **AirPlay** is another `Output` of the same player: the feeding thread writes the same samples to it, so
  gapless, equalizer and crossfade work as on the phone. **Chromecast and DLNA** fetch the track
  from a small server of ours and are told what to do; `Player.java` then follows the
  device instead of an output. Rules of the protocols: `crates/cast/src/doc.md`.
- `Player.java`'s thread decides alone. The native side only says that there is news, so a
  switch never crosses a track change. When a device is lost, the phone takes over, paused.
- Android drops multicast unless an app holds a lock. `PlayOnPage` holds it while it is open, and
  discovery runs only then. While casting, the foreground service, wake lock and Wi-Fi lock stay
  as for playback, so the screen may go off.
- An app that targets Android 17 needs the permission `ACCESS_LOCAL_NETWORK` for all of this, and
  for servers and the web remote at home. Raising `targetSdk` beyond 36 has to come with asking for it.

## Listening to the music itself

- **Models** are fetched only after `Models.ask` told the size and whether the network counts it, are
  checked by SHA-256, live in `noBackupFilesDir/models`, and can be deleted on the page
  that uses them.
- **The library analysis** (`similar.rs`) runs only in a job of `AnalysisJob`: while charging, or at
  once when the listener says so. It stops for heat (moderate thermal status or a battery at
  43 °C) and for memory, keeps what it has, and comes back later. Its threads run at background priority.
  Servers are analysed only over a network that is not metered. It needs Vulkan compute; without it
  the page says so.
- **Every instrument** (`chords.rs`, YourMT3+ on the CPU). Measured on an arm64 emulator: 400 MB with one worker and
  560 MB with two, most of it the two graphs. So it asks for 300 MB, 200 MB per
  worker and 300 MB that must stay free, refuses with the numbers if they are not there,
  and stops itself when less than half of that reserve is left. 20 s of music took 30 s with one worker, 17 s with two.
- Neither is in the 32-bit library: the address space is too small next to a graphics driver,
  and these phones have too little memory anyway. The views do not show them there.

## The 3D cover

`cover_art_3d` has models, physics and the shader. The desktop draws them with `wgpu`; here
`build.rs` has `naga` translate the same WGSL to GLSL ES 3.0, and `ArtPainter` draws it.
That adds 140 KB to the APK. `wgpu` is only in the 64-bit libraries, for the analysis, and only with
Vulkan, which not every phone has; it would have needed its OpenGL backend and to be in all three. Frames are drawn only while the object is visible and moves.

## The web remote

`pawse_remote` serves the desktop's page (`web/`), `library_access` answers it. As on the desktop it is off by
default and has no password: whoever is in the network can control the music. So the server binds
only to the private addresses of Wi-Fi and cable, one by one, never to all, and `WebRemote` moves it when the
network changes. While it is on, the foreground service and its notification stay, which is also
how it can be turned off. Playback belongs to Java's thread, so a wish from a browser is noted and Java
is told (`remote.wish`).

## Bit-perfect output

`Exact` asks Android 14 for a mixer attribute with `MIXER_BEHAVIOR_BIT_PERFECT` in stereo at the track's rate, writes
integers of its width, and gives the attribute back when the output closes. `exact.rs` decides what
the indicator says, and it is strict: only if Android names that attribute as the one in force and
routes to that DAC, and the track is lossless stereo with no more bits than the output, at its own
rate, without equalizer, normalization, crossfade or a volume below full. Everything else is a reason that is shown.
No emulator has a USB DAC: the way past the mixer has never run.

## Updates

- `updates.rs` looks at `releases/latest` of `CodePls302/pawse` when the app is opened, at most every six
  hours and only if that is on, and tells of a version once. Fetching and installing take a tap each time.
- Refused: a release without an APK for the phone, an APK from another address, without a SHA-256
  digest or with a wrong one (this side); another package, another signer, a version code that is not the one the tag
  stands for or not above the installed one (`Updater`). Unlike the desktop, a missing digest is not let through.
- `REQUEST_INSTALL_PACKAGES` only makes the switch in Android's settings appear; the app leads there after
  the listener started an update. The installer session always requires the user's consent.
- Version codes and the server for tests: `.docs/building.md`, "Releases and updates".

## Size

Choices behind the `android` profile, for arm64 and measured on an emulator on an M-series
Mac with the first version of the app (decoding speed as a multiple of real time;
`stream.rs`, `decode_speed` repeats it):

| `opt-level` | library | FLAC | MP3 | AAC | ALAC 96/24 | Opus | DSD64 |
|---|---|---|---|---|---|---|---|
| `z` | 4.35 MB | 680 | 521 | 1075 | 177 | 401 | 28 |
| **`s`** | 4.78 MB | 1113 | 629 | 1439 | 198 | 411 | 93 |
| `3` | 5.96 MB | 1349 | 1597 | 1983 | 218 | 467 | 98 |

`3` for the decoders only, on top of `z`, comes out no smaller than `s` and no faster where
it matters. Fat LTO needs `crate-type = ["cdylib"]` alone, an `rlib` beside it disables it.

`build.rs` packs the relocations in Android's own format, which Android 8 reads: 0.5 MB less.
What the larger parts cost in the APK: nine free fonts 0.6 MB (`assets/fonts`, with their
licence), the formats beyond the common ones 0.2 MB. In the library lofty is the biggest
(0.7 MB), then libopus, Rust's `core` and SQLite.

What casting, the 3D cover, the web remote, chords and updates added together: 2.5 MB, the
difference on 32 bits, where the models are not built in. On 64 bits what runs the models
(`wgpu` with `naga` for the sound analysis, `tract` for YourMT3+) adds 11 MB, most of it
`tract`. That runs at `z` but for its kernels in `tract-linalg`: 1.8 MB less than at `s`.
Those pages are only mapped, not read, until a model is used.
