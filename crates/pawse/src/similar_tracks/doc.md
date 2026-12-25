# similar_tracks

The desktop side of `crates/similar_tracks` (read its `doc.md` first): when the analysis runs, "radio
from this track" and "mix other artists into the queue" (menu in the queue panel header), a queue
that runs out continuing as a radio, genres by sound in the library views, and a progress dialog in
Settings.

Not here: the analysis, the search and the re-ranking (the crate), the queue itself
(`playback_queue.rs`, `pawse/src/doc.md`), how the library views draw genres
(`library_views/doc.md`).

## Files

- `mod.rs` — the `State` global, `setup` / `set_enabled` / `shutdown`.
- `actions.rs` (`start_radio` / `mix_queue`), `menu.rs`, `autoplay.rs`, `indexing.rs` (the dialog),
  `genres.rs` (display side of genres by sound).

## Switches

Settings → General, group "Recommendations" (`similar_group` in `settings_view.rs`).

- `similar_tracks_enabled` (off by default) turns on the analysis and everything below. Its
  description speaks of the result and says the analysis is local and the first pass can take a
  while; no threads or model download.
- `similar_autoplay` (on by default, also for a `settings.json` that predates it) is the queue
  continuation; `sound_genres_shown` (off by default) is the display of genres by sound only. Both
  are greyed out and shown off while the main switch is off or there is no GPU, their own values
  kept.
- The analysis needs a graphics card. Without a hardware adapter the main switch is disabled and
  shown off and the queue menu never shows; the stored setting is kept, so the same `settings.json`
  on a machine with a GPU turns the analysis on.

## Lifecycle

- `start` needs a GPU verdict first (`Gpu::Unchecked` → `adapter_name`). The check never runs while
  the feature is off: it loads the platform's GPU drivers, which users of a disabled feature should
  not pay for, and a broken driver must not take the app down for them. So a machine without a GPU
  learns it when the switch is first turned on; `check_gpu` then touches `SettingsStore` so the
  views' settings observers drop what they loaded.
- `CatalogChanged` and `RemoteSyncFinished` queue a pass; why only these is in the crate's doc.

## Radio, mix, continuation

- `start_radio` replaces the queue with the playing track's entry (read again when the radio is
  ready) and the radio, without asking even for a custom queue — the user picked it looking at the
  queue. Playback is not touched; shuffle shuffles the radio.
- `mix_queue` draws `GAP` per anchor (the current track and every own track after it) and `mix_in`
  puts each block right after its anchor. Mixing again re-rolls: it first drops the mixed tracks after
  the current one; mixed tracks already heard stay and are never part of the basis.
- Continuation: `services::advance_on_track_end` finds no next track and, unless the sleep timer's
  "stop at the end of the track" is armed, calls `continue_ended_queue`. It needs the analysis running
  and `similar_autoplay` on (read then). Until the queue has really ended, "add to queue", repeat,
  shuffle and playlist-backed sources behave as without the feature. An automatic action does not
  notify; what goes wrong is logged.
- Its seeds are the last `SEEDS` tracks this queue really played (`QueueSnapshot::played_tail`),
  searched from their mean: albums often end on an outlier (outro, acoustic or hidden track). A tail
  without the track that ended falls back to that track alone.
- Mix and continuation change the queue only through `mix_in` / `continue_with`, which compare a
  `QueueSnapshot` (ids and current index) and change nothing on a mismatch: a track that ended
  meanwhile would shift every block by one anchor and could put the now-current mixed track right
  after itself. Both leave the custom flag as it was (a generated list is replaced by the next click
  without asking, a hand-built queue stays protected) and set the source to `Unknown` (a
  playlist-backed queue is rebuilt from the playlist on every edit and would silently drop the
  additions).
- The queue view refreshes through `OnApplied` (registered by `QueueView::new` via
  `set_queue_refresh`; scrolls to the current track) before `queue_mutated`, so `QueueChanged` does
  not jump to the bottom the way it does for "add to queue".

## Genres by sound

- The user switches only the display. `genres::shown` needs `sound_genres_shown`, the main switch and
  a GPU, so the views agree with the Settings switch even when an earlier session left genre rows in
  the database. Off, the views run their tag-only queries.
- On the Genres tab tags and genres by sound are one list by name, all alike: a genre both tagged and
  heard is one row, and its page holds the tracks of both. Not dimmed there: a row gathers tracks
  from the whole library, so a heard genre whose name matched one tag looked tagged while one without
  a match looked apart — the mark said "no tag happens to share the name", not "from the analysis".
  An album's genres are about that one album, so there dimming (`dimmed`, `tooltip`) stays honest.
- Never in the files or the tag editor: the rows live in their own table and the album export's genre
  stays the first tag genre.

## Dialog and menu

- The "Indexing" button shows only while the analysis is running, so the dialog never opens onto
  "off". Failed candidates are counted against the catalog, so a removed folder does not inflate
  them. The count line avoids plural agreement ("Tracks analysed: N of M"): no language needs plural
  forms. The note on an unreachable server says its tracks are tried again at the next library
  update, since its return starts nothing.
- `queue_menu` shows only while the queue has tracks and the analysis is running; radio, the most
  used, is nearest the trigger and disabled with no current track.
- `compact` (the mini player's queue) drops the hints, the separator and the "Tracks" label,
  leaving three rows that fit the mini player's default strip. gpui fits a popup into the window by
  moving it, never by shrinking it, and a scrolling menu squeezes its rows, so the menu is made
  shorter instead.

## Checking by hand

Turn the switch on in an isolated `HOME` with a small folder of music and watch `logs/pawse.log` for
`similar tracks:` lines. The owner's quality gauge is `.plans/smart-playlists-poc/scripts/analyze.py`
over `track_embeddings` (~0.48 on `../music-test`); much lower means the audio preparation drifted.
On macOS an idle background app is slowed by App Nap, so speeds from a shell-launched build mislead.

## Decisions

Owner's calls; ask before changing.

- Continuation is not gapless: the next track is another artist's, so the pause of one build is not
  heard. Building it ahead was tried and dropped — appending then changed the queue under "add to
  queue", repeat and the playlist source for the whole last track, and holding the list aside only to
  save that pause was not worth the code.
- No "Refresh" button in the dialog.
- Genre names are compared by `to_lowercase` only (tag `Trip-Hop` and heard `Trip Hop` are two
  rows); the Genres tab does not dim heard genres.
