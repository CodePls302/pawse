# pawse_android

The native half of the Android app: library, decoding, queue and gapless playback behind a
small JNI surface, built as `libpawse.so`. The Java half in `android/` draws the views and
owns what only Android can give: the audio output, media session, permissions and MediaStore.

It is a separate front end because GPUI has no Android backend. Everything below the UI is
the desktop's: `music_library`, `music_indexer`, `audio_decoder`, `dsd`, `loudness`,
`equalizer`, `spectrum`. `audio_engine` is not used, it depends on GPUI and on an output
that pulls; this player is pulled from by one Java thread instead.

## Files

Rust:
- `jni.rs` — every exported function, the process-wide `App`, the logcat logger. The only
  file with unsafe code; the rest of the crate denies it.
- `player.rs` — `Player`: decode, gain and equalizer into the output's buffer, what follows
  what, the spectrum tap. `queue.rs` — order, shuffle, repeat, saving. `timeline.rs` — which
  track and position the playback head is at. `stream.rs` — one file as stereo `f32`.
- `library.rs` — `Library`: scan, the lists, search, covers. `rows.rs` — a list row and its
  encoding.

Java, in `android/app/src/main/java/io/github/codepls302/pawse/`:
- `Native` — the declarations. `Row` — the decoder for `rows.rs`.
- `Player` — the output and the thread that feeds it, audio focus, commands from the UI.
  `PlaybackService` — foreground service, media session, notification.
- `Scanner` — MediaStore to `Native.scan`. `Covers` — bitmap loading and cache.
- `MainActivity` — the window, page stack, mini player, menus. `Page` and its subclasses —
  one screen each. `RowView`, `RowAdapter`, `SpectrumView` — drawn by hand. `Ui`, `Theme` —
  building and colouring views. `Settings` — preferences.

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
- No timers while paused or in the background. The feeding thread sleeps until the output's
  buffer is half empty and not at all when paused; the output, file and decoder are released
  30 s after a pause. Progress and spectrum ticks run only while on screen.
- Lists stay on this side behind handles, rows are fetched as they scroll in. A closed or
  invented handle is an empty list.
- A panic must not cross into Java: `with` catches it and returns the type's default. That
  is why the profile unwinds; with `panic = "abort"` one bad file would end the app.
- Without *Read all files* the app sees only what MediaStore calls audio. That leaves out
  `.ape`, `.dsf`, `.dff`, `.cue`, folder covers and `.lrc`.

## Size

Choices behind the `android` profile, for arm64 and measured on an emulator on an M-series
Mac (decoding speed as a multiple of real time; `stream.rs`, `decode_speed` repeats it):

| `opt-level` | library | FLAC | MP3 | AAC | ALAC 96/24 | Opus | DSD64 |
|---|---|---|---|---|---|---|---|
| `z` | 4.35 MB | 680 | 521 | 1075 | 177 | 401 | 28 |
| **`s`** | 4.78 MB | 1113 | 629 | 1439 | 198 | 411 | 93 |
| `3` | 5.96 MB | 1349 | 1597 | 1983 | 218 | 467 | 98 |

`3` for the decoders only, on top of `z`, comes out no smaller than `s` and no faster where
it matters. Fat LTO needs `crate-type = ["cdylib"]` alone, an `rlib` beside it disables it.

## Left out

Jellyfin, Subsonic, DLNA, Spotify, YouTube Music, torrents, casting and the web remote (the
app has no network code and no internet permission), scrobbling, Discord, crossfade, lyrics,
tag editing, genres, `.m3u` files, radio and similar tracks, transcription, 3D cover art,
further themes, spectrum styles and languages, MKV, CAF, ADPCM, MP1 and MP2.
