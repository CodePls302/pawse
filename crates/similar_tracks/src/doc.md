# similar_tracks

Tracks that sound alike, built on `audio_embedding` vectors, for the desktop and the Android app: a
background analysis of the library (vector, style scores and genres by sound, saved per track), a
streaming nearest-neighbour search, a re-ranking step, and on top of them a radio and a mix of other
artists. No GPUI and no settings: the app decides when an `Analysis` runs and passes `Options`.

Not here: decoding, windows and the model (`audio_embedding/src/doc.md`,
`audio_embedding_gpu/src/doc.md`), the tables and their queries (`music_library/src/doc.md`, "Sound
vectors"), cache, whole downloads and range reads (`online/src/remote_media/doc.md`,
`media_stream/src/doc.md`), the queue and the interface (`pawse/src/similar_tracks/doc.md` for the
desktop, `pawse_android/src/doc.md` for the phone).

## Files

- `lib.rs` — `Analysis` (a running thread; dropping it stops it), `SimilarTracks` (cheap `Clone`
  handle for searching, with `status()`), `Options`, `Phase` / `Status`.
- `worker.rs` — the `similar-tracks` thread: model, a pass, the prepare / GPU pipeline, the
  collector that saves. `fetch.rs` — the server half of a pass (`Board`, `Fetcher`, `Gate`).
- `neighbors.rs` — streaming search, cached mean. `rerank.rs` — pure re-ranking (no database).
  `pool.rs` — search results to `Candidate`s and back to `Track`s.
- `radio.rs`, `mix.rs`, `genres.rs` (names and thresholds of genres by sound).

## Options

- `prepare_threads` — the desktop's default is half the cores, at most `MAX_PREPARE_THREADS`; a phone
  passes one or two.
- `servers` — asked at the start of a pass's network phase: without it the server tracks wait for
  the next pass. The desktop always says yes, a phone only on an unmetered network.
- `once` — the thread ends after its first pass, however that went, and the receiver of
  `Analysis::start` hears of it (`is_over`): a phone analyses in jobs, which have to say when they
  are over.

## Lifecycle

- Each start is a new thread with its own `Shared`; stopping sets its stop flag and drops its request
  channel. It ends the pass at the next track, model run, download poll or ranged request and
  cancels a model download; the `ping` after a failed download is not cancellable. A quick off/on can
  leave the old pass finishing next to the new instance; both only add rows, and
  `model_file::ensure` allows one download at a time.
- The model lives in `dirs::data_dir()/pawse/models/`, not the cache dir, which users and the OS
  clear.
- Before any pass the thread drops vectors of other `EMBEDDING_VERSION`s (`prune_embeddings`, genres
  by sound included). It needs no model, so a new version that cannot get its weights or pass the GPU
  check still does not leave the old version's genres on screen — new labels may number them
  differently.
- A pass with nothing to analyse ends after listing candidates (no GPU, no network). Otherwise it
  **drops the `Device` at the end**: its GPU buffers are large and passes are rare.
- `CatalogChanged` and `RemoteSyncFinished` queue a pass; the queue is `bounded(1)`, so passes never
  overlap and events during a pass collapse into one follow-up. Not `ScanComplete`: every window
  activation and watcher event rescans, and an unchanged rescan sends it alone — as a trigger it
  restarted the server downloads each time the user switched to the window. A server coming back
  does not start a pass either; its waiting tracks are tried at the next one.
- `Model::Missing` (download or weights failed) is retried every `LOAD_RETRY` or at the next library
  event; `Unavailable(NoGpu | GpuFailed)` is final for the session. A weights file that does not
  parse, or a probe that fails on every adapter, first goes through `discard_if_corrupt`: a damaged
  file becomes `Missing` and is downloaded again, not `GpuFailed`.

## The pipeline

- A local file or a server track already in the media cache goes to the prepare threads; the cache is
  asked with `peek_cached`, never `cached`, which touches the file for the LRU, and walking the
  library would reorder what gets evicted. Other server tracks become `ServerFile`s, grouped by
  remote file (a cue image is one file, many tracks).
- A panic in `submit` re-runs the batch's tracks one at a time, so only the guilty track fails; a
  panic in `wait` is a model error for the batch.
- A result — vector, 400 style scores and the genre rows — is one `TrackAnalysis`, so a track with a
  vector always has its genres.
- `Shared::saved` (`bounded(1)`, a busy UI coalesces) becomes `LibraryEvent::SoundGenresChanged`,
  sent every `ANNOUNCE_EVERY` saved tracks and at the end of a pass that saved any — not on every
  save: the album list re-reads its genre map on the event, and a first pass saves every half second.
- `stop` is the user or the app; `halt` is the pass ending itself (model or database error). After
  either, the collector keeps saving what still arrives until every thread has left.

## Server tracks

Local files go first: `similar-fetch` joins the prepare threads before it starts, so the network
phase takes no CPU from CPU-bound local work. A server file is read one of two ways (`Mode`).

- **Ranges** — FLAC, WAV and AIFF on a source that serves byte ranges: the decoder runs on a
  `RangeReader`, so only what `prepare` reads crosses the network; a FLAC's 32 windows are placed by
  bytes, one request each (`audio_embedding/src/doc.md`, "A whole FLAC"). Not Symphonia's seek over
  the network: servers pay per request, not per byte. The vector must equal the one from a local
  copy; a test compares the patches bit for bit.
- **Whole** — downloaded, then decoded from the file: files under `SHORT_TRACK_MS` in total (the
  windows would cover the whole track; unknown durations do not count as short); torrents (pieces are
  1–4 MB, scattered reads would fetch more than the file); lossy formats and M4A (decoded whole
  anyway; an M4A may be ALAC, but telling it from AAC needs the file); APE and DSD; and every file of
  a source that answered the first range request without a range (`RangeError::Unsupported`: the file
  returns to its queue and `Board::no_ranges` switches the source to whole).
- Limits are for the network, not the CPU: `PER_SOURCE_RANGED` per ranged source, at most
  `PER_SOURCE` of them whole; torrents and sources without ranges `PER_SOURCE`; `MAX_DOWNLOADS` in
  all. Torrents come last, so when the total binds servers go first. A torrent loaded for a download
  keeps the torrent session running, so it uploads per its setting even with nothing playing.
- A file downloaded whole is decoded only when a `Gate` slot (`prepare_threads()` of them) is free, so
  the network phase takes no more CPU than the local one. A ranged read takes no slot: it mostly
  waits on the network, and a slot held through that would cut the reads to the core count.
- Whole downloads go into `<cache dir>/pawse/analysis/<pid>-<instance>/`, outside the media cache so
  a first pass over a big server evicts nothing cached for listening; a `Scratch` guard deletes the
  file on every exit. A folder per instance keeps a quick off/on from cleaning up the new one's
  downloads; a starting worker removes folders left by other process ids.
- Downloads can take hours, so threads give way between files when a new pass is requested
  (`superseded`: the inbox is not empty). A pass empties the inbox right before it reads the
  candidates; otherwise the second of two back-to-back events (a sync with changes sends
  `CatalogChanged` and `RemoteSyncFinished`) would make it skip its downloads.
- A failed download or ranged read is followed by a `ping` of its source (`network_failure`); a ranged
  read's network error is told from a decode error by the reader's `ReadFailure`, checked even when
  `prepare` succeeded, so a vector from a fallback that ran after a network error is never saved. A
  source that answers had a problem with this file: its tracks fail (`EmbedError::Network`, session
  only). A source that does not answer, is no longer configured, or is a torrent is unreachable: its
  queue is dropped, its tracks count in `Progress::unreachable` and wait for the next pass, not
  marked failed. Torrents are never pinged: their `ping` only looks at local state, so a torrent
  without seeders would answer and each file would wait out its timeouts.

## Failures

- A track that fails (decode error, shorter than a second, a non-finite vector whose GPU re-check
  passed) is remembered in memory for the session, no table; one broken file does not end the pass.
- A model or database error halts the pass. A database error leaves the phase `Stopped`; the next
  library event resumes. A model error (GPU fault, failed wait, a probe that stops agreeing) makes
  that `Device` refuse every later run, and `after_analysis` decides:
  - at least one vector saved in the pass → `Faulted` / `GpuRetry`: after `GPU_RETRY` (or a library
    event) the next pass opens a new `Device`, whose load-time probe decides;
  - nothing saved → `GpuFailed` for the session at once. Otherwise a card that passes the probe but
    faults on real work would be reopened every 30 s forever; with this rule every retry follows
    progress, so retries end with the library.

## Search and re-ranking

`Neighbors::search` streams every vector of the current version through one `TopN` per query, so
memory does not grow with the library. A query knows only a vector, a count, nearest or farthest, and
ids to skip; choosing the ids is the caller's job. Scores are centred cosines over catalog tracks
only, so an offline source takes no places in a top-N.

- The centring mean is cached and computed under its mutex, so `invalidate` (every save, the start of
  a pass, a prune) waits for a computation in flight: a mean never outlives the save that made it
  stale. `mean_of` is one streaming pass, so its cost does not grow with a long queue.
- Nearest neighbours alone are mostly the seed's own artist, so candidates are re-ranked greedily, one
  pick at a time: `score + familiarity bonus − recent penalty + noise − artist × (tracks of its artist
  already taken) − repeat × (same artist as the previous pick)`. `Taken` grows with every pick, so the
  penalty spreads an artist through the list; no hard per-artist limit. Album is not a signal.
- Dropped: unavailable tracks, tracks under `MIN_DURATION_MS` (unknown length passes), tracks below
  `MIN_SCORE` (less alike than a random pair; a small library gives a shorter list, not one padded
  with the opposite sound) and a second copy of the same first artist + normalised title. Tracks
  without an artist are neither penalised nor deduplicated.
- Noise is Gumbel from an `StdRng` seeded by the caller: the same seed gives the same list (tests),
  the app passes a random one so pressing again gives another list. `Weights::default()` was tuned on
  about a dozen picks by simulation over real neighbour lists, so the far end of a 100-track radio
  leans more on the penalties than on the sound.

## Radio and mix

- `radio(seeds, skip, …)`: one seed is searched from its own vector, several from the mean of theirs;
  seeds without a vector are left out. One pass answers two queries: the nearest overall and the
  nearest without any track of the seeds' first artists — without the second, a big discography fills
  the pool and the re-ranking has no one else to pick. Each seed artist counts once in `Taken` however
  many seeds it has (five tracks of one album must not push it five penalties down). `skip` is empty
  for the menu's radio and the whole queue for the continuation.
- `mix` searches from the mean of the queue's own tracks, skipping what stays in the queue and every
  track of their first artists, so only other artists come in.
- A continuation is a radio from the last `SEEDS` tracks a queue really played, searched from their
  mean: albums often end on an outlier (outro, acoustic or hidden track).

## Genres by sound

- Both networks run in every analysis run, so the analysis needs no extra pass, download or switch.
- The thresholds differ on purpose: an album gets the genres whose mean score over its analysed
  tracks reaches `ALBUM_MIN` (at most `PER_ALBUM`, tag genres left out); a track belongs to a genre
  page from the higher `TRACK_MIN` — pages hold tracks that clearly sound like the genre, so they can
  hold part of an album. A genre only heard is listed with at least `MIN_TRACKS` tracks.

## Decisions

Owner's calls; ask before changing.

- GPU only, no CPU fallback.
- Prepare threads are half the cores, at most `MAX_PREPARE_THREADS`: a plain rule, not a load-driven
  governor. All analysis threads run at normal priority — raising it needs OS calls (`unsafe`), and
  parking those in a crate only because `unsafe` is allowed there is not worth it.
- Retry the GPU only for a card that can pass the probe. Vectors saved before a failed periodic check
  are kept. No pop-up notices in v1: the phase shows in the dialog, progress goes to the log.
- `SHORT_TRACK_MS` and `PER_SOURCE_RANGED` are the owner's choices (ranged requests are small and a
  few tracks at once hide each other's latency).
- `GAP` draws 1–3 per anchor: the queue should become mostly new music, not the same queue with a few
  extra tracks.
