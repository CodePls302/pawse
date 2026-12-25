# app_core

What both apps know about music that is neither a widget nor a platform call: rules, maths and
value types, with their tests. The desktop wraps these in GPUI entities, the Android app calls
them behind JNI.

Belongs here: anything both need that can be tested without a window. Does not: GPUI,
`std::thread`, the network, a choice of file location. Dependencies cost the phone app its
size, so a new one has to earn it.

## Files

- `settings.rs` — the settings' value types, their stored names, ranges and defaults. The
  desktop's `UserSettings` and the phone's `Preferences` are made of them and use the same
  keys.
- `queue.rs` — repeat modes and where a queue came from. `crossfade.rs` — which two tracks may
  be mixed, and for how long. `sleep_schedule.rs` — the timer's clock and fade.
- `view_order.rs` — order and sections of albums and artists. `fuzzy.rs` — search ranking.
- `playlist_files.rs`, `playlist_import.rs` — `.m3u`/`.pls` files, one-off or followed.
  `playlist_merge.rs` — joining two playlists. `playlist_look.rs` — a playlist's own theme and
  spectrum. `playlist_summary.rs` — its header.
- `lyric_rows.rs`, `lyrics_wave.rs` — which line sounds, how far it is sung, how lines move.
- `tag_edit.rs` — tags of a track or album: the file, then the rows a rescan would give.
- `ai_prompt/` — the prompt from library and history, and reading the answer.
- `bit_perfect.rs` — why a signal is not bit-perfect, in words.
- `covers/` — where an album's cover file may be written.
