//! Everything the app asks for once in a while, by name and with JSON both ways. What runs
//! often, or per row or frame, has a function of its own in `jni.rs`.
//!
//! Commands run on the app's worker threads, never on the main one.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use app_core::ai_prompt::{self, Detail, Mode, Period, PromptOptions, answer, taste};
use app_core::covers::{folder, plan};
use app_core::playlist_files::{self, FilesOutcome};
use app_core::playlist_merge::{
    LosslessFilter, MergeFilter, MergeOrder, MergeSetMode, MergeTrackMeta, compute_facets,
    evaluate_merge, extract_format, suggested_merge_name,
};
use app_core::queue::QueueSource;
use app_core::tag_edit::{AlbumTagEdits, TagEditFailure, apply_album_tags, apply_track_tags};
use app_core::{eq_profiles, lyric_rows, playlist_summary};
use i18n::{phone_text, playlist_import_strings, strings, tools_strings, track_menu_strings};
use music_library::{LibraryRepository, SqliteLibrary, StoredSpectrogram, Track, lyrics_source};
use serde_json::{Map, Value, json};
use tag_writer::{CoverEdit, RawTag, TrackTagEdits};
use track_analysis::probe;

use crate::app::{App, Scene, lock};
use crate::chords::Piece;
use crate::library::Library;
use crate::online_commands;
use crate::player::Player;
use crate::queue::random_seed;
use crate::rows::{self, Kind, Row};
use crate::timer::Moment;

pub type Answer = Result<Value, String>;

const NAME_MAX_CHARS: usize = 60;
const RATE: f64 = 48_000.;

/// Arguments by name, with a readable complaint when one is missing.
pub struct Args<'a>(&'a Value);

impl<'a> Args<'a> {
    pub fn get(&self, name: &str) -> Option<&'a Value> {
        self.0.get(name).filter(|value| !value.is_null())
    }

    pub fn id(&self, name: &str) -> Result<i64, String> {
        self.maybe_id(name)
            .ok_or_else(|| format!("{name} is missing"))
    }

    pub fn maybe_id(&self, name: &str) -> Option<i64> {
        self.get(name).and_then(Value::as_i64)
    }

    pub fn index(&self, name: &str) -> Result<usize, String> {
        usize::try_from(self.id(name)?).map_err(|e| e.to_string())
    }

    pub fn text(&self, name: &str) -> Result<&'a str, String> {
        self.maybe_text(name)
            .ok_or_else(|| format!("{name} is missing"))
    }

    pub fn maybe_text(&self, name: &str) -> Option<&'a str> {
        self.get(name).and_then(Value::as_str)
    }

    pub fn on(&self, name: &str) -> bool {
        self.get(name).and_then(Value::as_bool).unwrap_or(false)
    }

    pub fn texts(&self, name: &str) -> Vec<String> {
        let list = self.get(name).and_then(Value::as_array);
        let texts = list.into_iter().flatten().filter_map(Value::as_str);
        texts.map(str::to_string).collect()
    }

    pub fn ids(&self, name: &str) -> Vec<i64> {
        let list = self.get(name).and_then(Value::as_array);
        list.into_iter()
            .flatten()
            .filter_map(Value::as_i64)
            .collect()
    }

    pub fn paths(&self, name: &str) -> Vec<PathBuf> {
        self.texts(name).into_iter().map(PathBuf::from).collect()
    }

    pub fn moment(&self) -> Result<Moment, String> {
        let uptime = u64::try_from(self.id("uptime")?).unwrap_or(0);
        Ok(Moment::new(uptime, self.id("local")?))
    }
}

/// Run a command. A failure comes back as `{"error": …}`, meant for the listener.
pub fn call(app: &'static App, name: &str, args: &str) -> String {
    let answer = serde_json::from_str(args)
        .map_err(|e| e.to_string())
        .and_then(|args: Value| run(app, name, &Args(&args)));
    answer
        .unwrap_or_else(|error| {
            log::warn!("{name}: {error}");
            json!({ "error": error })
        })
        .to_string()
}

pub fn text_of(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn run(app: &'static App, name: &str, args: &Args) -> Answer {
    let (group, action) = name.split_once('.').unwrap_or((name, ""));
    match group {
        "look" => Ok(app.look(&Scene {
            playing: args.on("playing"),
            dark: args.on("dark"),
            cover: args.maybe_id("cover").filter(|cover| *cover > 0),
            still: args.on("still"),
        })),
        "themes" => Ok(themes()),
        "languages" => Ok(i18n::Lang::all()
            .iter()
            .map(|lang| json!([lang.code(), lang.display_name()]))
            .collect()),
        "details" => details(app, args.id("track")?),
        "graph" => graph(app, args.id("track")?),
        "lyrics" if action == "save" => save_lyrics(app, args),
        "lyrics" => lyrics(app, args),
        "tags" => tags(app, action, args),
        "playlist" => playlist(app, action, args),
        "group" => group_of_playlists(app, action, args),
        "merge" => merge(app, action, args),
        "liked" => {
            let repo = app.library.repo();
            repo.move_liked_track(args.index("from")?, args.index("to")?)
                .map_err(text_of)?;
            Ok(Value::Null)
        }
        "ai" => ai(app, action, args),
        "cast" => cast(app, action, args),
        "similar" => app.similar.run(action, args),
        "chords" if action == "analyse" => listen_for_chords(app, args),
        "chords" => app.chords.run(action, args),
        "exact" => crate::exact::state(app, args),
        "remote" => app.remote.run(action, args),
        "update" => app.updates.run(action, args),
        "covers" => save_cover(app, args),
        "eq" => equalizer(app, action, args),
        "timer" => timer(app, action, args),
        "welcome" => {
            let ids = app.library.welcome(&args.paths("files")).map_err(text_of)?;
            Ok(json!(ids))
        }
        _ => online_commands::run(app, group, action, args)
            .unwrap_or_else(|| Err(format!("no such command: {name}"))),
    }
}

fn themes() -> Value {
    look::themes::names()
        .map(|(name, dark)| {
            let theme = look::themes::theme(Some(name), dark);
            let shown = [
                theme.background,
                theme.foreground,
                theme.primary,
                theme.muted,
            ];
            json!({
                "name": name,
                "dark": dark,
                "colors": shown.map(|color| color.argb() as i32),
            })
        })
        .collect()
}

fn local_track(app: &App, id: i64) -> Result<(Track, PathBuf), String> {
    let track = app
        .library
        .find(id)
        .ok_or_else(|| strings().unknown.to_string())?
        .track;
    let path = track
        .local_file()
        .ok_or_else(|| strings().unknown.to_string())?
        .to_path_buf();
    Ok((track, path))
}

/// What there is of a track on this phone: its file, or what was kept of a server's.
fn file_here(app: &App, track: &Track) -> Option<PathBuf> {
    match track.local_file() {
        Some(file) => Some(file.to_path_buf()),
        None => app.network.media.cached(Path::new(&track.path)),
    }
}

/// Of a file, of a track, of the last one again, or else of the current one. What keeps it from being analysed is
/// shown on the page, not as an error of the command.
fn listen_for_chords(app: &App, args: &Args) -> Answer {
    let again = args.on("again").then(|| app.chords.piece()).flatten();
    let piece = if let Some(piece) = again {
        Ok(piece)
    } else if let Some(file) = args.maybe_text("file") {
        Ok(Piece {
            title: args.maybe_text("name").unwrap_or_default().to_string(),
            detail: String::new(),
            file: PathBuf::from(file),
            start_ms: 0,
            length_ms: None,
        })
    } else {
        let current = || app.player.queue().current().map(|entry| entry.track);
        let track = args.maybe_id("track").or_else(current);
        match track.and_then(|id| app.library.find(id)) {
            None => Err(phone_text("chords_nothing_plays", &[])),
            Some(listed) => match file_here(app, &listed.track) {
                None => Err(phone_text("chords_not_here", &[])),
                Some(file) => Ok(Piece {
                    title: listed.track.title.clone(),
                    detail: listed.artists.clone(),
                    file,
                    start_ms: listed.track.start_offset_ms,
                    length_ms: listed.track.duration_ms,
                }),
            },
        }
    };
    let every_instrument = args.on("every_instrument");
    if let Err(why) = piece.and_then(|piece| app.chords.analyse(piece, every_instrument)) {
        app.chords.fail(why);
    }
    Ok(Value::Null)
}

fn details(app: &App, id: i64) -> Answer {
    let listed = app
        .library
        .find(id)
        .ok_or_else(|| strings().unknown.to_string())?;
    let track = &listed.track;
    let repo = app.library.repo();
    let (s, t) = (strings(), track_menu_strings());
    let (album_artists, genres) = match track.album_id {
        Some(album) => (
            repo.album_artists(album).map_err(text_of)?.join(", "),
            repo.album_genres(album).map_err(text_of)?.join(", "),
        ),
        None => Default::default(),
    };
    let path = track.local_file().map(Path::to_path_buf);
    let here = file_here(app, track);
    let probe = here.as_deref().map(probe::probe).unwrap_or_default();
    let number = |n: Option<i32>| n.filter(|n| *n > 0).map(|n| n.to_string());
    let suffix = Path::new(&track.path).extension();
    let suffix = suffix.map(|suffix| suffix.to_string_lossy().to_ascii_uppercase());
    let place = match (&path, track.remote()) {
        (Some(path), _) => Some(path.to_string_lossy().into_owned()),
        (None, Some(reference)) => app.network.name_of(reference.source_id),
        (None, None) => None,
    };
    let mut format = probe
        .codec
        .and_then(probe::codec_label)
        .map(str::to_string)
        .or(suffix);
    if track.is_cue {
        format = format.map(|format| format!("{format} (CUE)"));
    }
    let dsd = probe.dsd_rate;
    let rate = match dsd {
        Some(rate) => Some(format!("DSD{}", rate / 44_100)),
        None => probe.sample_rate.map(probe::fmt_sample_rate),
    };
    let lossless = probe.codec.is_some_and(probe::is_lossless);
    let depth = probe.bit_depth.filter(|_| dsd.is_none() && lossless);
    let bitrate = track.bitrate.filter(|kbps| *kbps > 0 && dsd.is_none());
    let rows = [
        (&s.tag_album, Some(listed.album.clone())),
        (&s.tag_album_artists, Some(album_artists)),
        (&s.tag_track_number, number(track.track_number)),
        (&s.tag_disc_number, number(Some(track.disc_number))),
        (&s.tag_year, number(track.year)),
        (&s.tag_genres, Some(genres)),
        (&t.duration, track.duration_ms.map(rows::duration)),
        (&t.format, format),
        (&t.sample_rate, rate),
        (&t.bit_depth, depth.map(|bits| format!("{bits}-bit"))),
        (&t.bitrate, bitrate.map(|kbps| format!("{kbps} kbps"))),
        (&t.file_size, probe.size.map(|bytes| s.size(bytes))),
        (&t.location, place),
    ];
    let rows: Vec<Value> = rows
        .into_iter()
        .filter_map(|(label, value)| {
            let value = value.filter(|value| !value.is_empty())?;
            Some(json!([label.to_string(), value]))
        })
        .collect();
    Ok(json!({
        "title": track.title,
        "artists": listed.artists,
        "cover": track.cover_art_id,
        "rows": rows,
        "path": path.map(|path| path.to_string_lossy().into_owned()),
    }))
}

/// The spectral graph: `cells` are strengths of `bands` per slice as hexadecimal digits.
fn graph(app: &App, id: i64) -> Answer {
    use track_analysis::spectrogram::{FileFingerprint, SPECTROGRAM_VERSION, analyze_file};
    let track = app.library.find(id).map(|listed| listed.track);
    let track = track.ok_or_else(|| strings().unknown.to_string())?;
    let path = file_here(app, &track).ok_or("not on this phone")?;
    let repo = app.library.repo();
    let file = FileFingerprint::of_path(&path).ok_or("the file is gone")?;
    let kept = repo
        .track_spectrogram(id, SPECTROGRAM_VERSION, file.mtime_secs, file.size)
        .unwrap_or_default();
    let (slices, bands, cells, rate) = match kept {
        Some(row) => (row.slices, row.bands, row.data, row.sample_rate),
        None => {
            let never = std::sync::atomic::AtomicBool::new(false);
            let made = analyze_file(&path, track.start_offset_ms, track.duration_ms, &never)
                .map_err(|e| format!("{e:?}"))?;
            let row = StoredSpectrogram {
                item_id: id,
                file_mtime: file.mtime_secs,
                file_size: file.size,
                slices: made.slices,
                bands: made.bands,
                duration_ms: made.duration_ms,
                sample_rate: made.sample_rate,
                data: made.cells,
            };
            if id > 0
                && let Err(error) = repo.save_track_spectrogram(SPECTROGRAM_VERSION, &row)
            {
                log::warn!("cannot keep a spectral graph: {error}");
            }
            (row.slices, row.bands, row.data, row.sample_rate)
        }
    };
    let cells: String = cells.iter().map(|cell| format!("{cell:02x}")).collect();
    Ok(json!({ "slices": slices, "bands": bands, "rate": rate, "cells": cells }))
}

/// Byte ranges as the UTF-16 offsets Java counts in.
fn words(text: &str, words: &[lyrics::Word], end: Option<u32>) -> Value {
    let units = |at: usize| text.get(..at).map_or(0, |part| part.encode_utf16().count());
    words
        .iter()
        .map(|word| {
            json!([
                units(word.range.start),
                units(word.range.end),
                word.start_ms,
                lyric_rows::word_end(words, word, end),
            ])
        })
        .collect()
}

fn lyrics(app: &App, args: &Args) -> Answer {
    let id = args.id("track")?;
    let listed = app
        .library
        .find(id)
        .ok_or_else(|| strings().unknown.to_string())?;
    let mut variants = app.library.repo().lyrics_variants(id).map_err(text_of)?;
    if id < 0
        && let Ok(tags) = music_indexer::metadata::read_metadata(&listed.track.path)
    {
        variants.extend(
            tags.lyrics
                .into_iter()
                .map(|own| music_library::StoredLyrics {
                    source: lyrics_source::EMBEDDED.to_string(),
                    text: own.text,
                    not_found: false,
                }),
        );
    }
    // A words file that came, changed or went since the scan: the audio file beside it did not
    // change, so no scan looks there again.
    if !listed.track.is_cue {
        variants.retain(|variant| variant.source != lyrics_source::LRC);
        variants.extend(
            music_indexer::metadata::read_sidecar_lrc(listed.track.path.as_ref()).map(|text| {
                music_library::StoredLyrics {
                    source: lyrics_source::LRC.to_string(),
                    text,
                    not_found: false,
                }
            }),
        );
    }
    let (online, prefer_web) = app
        .settings
        .with(|s| (s.lyrics_from_internet && id > 0, s.lyrics_prefer_web));
    if !online {
        variants.retain(|variant| variant.source != lyrics_source::WEB);
    }
    let network = &app.network;
    if listed.track.is_remote() {
        let path = &listed.track.path;
        variants.extend(network.server_lyrics(id, path, args.on("fresh")));
    }
    let web = variants
        .iter()
        .find(|variant| variant.source == lyrics_source::WEB)
        .map(|variant| !variant.not_found);
    let has_sidecar = variants.iter().any(|v| v.source == lyrics_source::LRC);
    let choices = lyrics_source::choices(&variants, online && prefer_web);
    let wanted = args.maybe_text("source");
    // The rules of the desktop: the internet is asked for what is missing, or first.
    let on_its_own = args.on("auto")
        && (prefer_web || (choices.is_empty() && !network.is_asking(id)))
        && network.connection.is_up();
    if online && web.is_none() && (on_its_own || wanted == Some(lyrics_source::WEB)) {
        network.search_lyrics(id);
    }
    let searching = network.is_asking(id) || network.is_searching(id);
    let chosen = choices
        .iter()
        .find(|variant| Some(variant.source.as_str()) == wanted)
        .or(choices.first());
    let Some(chosen) = chosen else {
        return Ok(json!({
            "sources": [],
            "rows": [],
            "searching": searching,
            "can_search": online && web.is_none(),
            "not_found": web == Some(false),
        }));
    };
    let parsed = lyrics::parse_lrc(&chosen.text);
    let length = listed
        .track
        .duration_ms
        .and_then(|ms| u64::try_from(ms).ok());
    let rows = lyric_rows::build_rows(&parsed, length);
    let shown: Vec<Value> = rows
        .iter()
        .enumerate()
        .map(|(at, row)| {
            let end = lyric_rows::row_end(&rows, at, length);
            let fill = lyric_rows::fill_span(&rows, at, length);
            let mut out = Map::new();
            out.insert("text".into(), json!(row.text.to_string()));
            out.insert("time".into(), json!(row.time_ms));
            out.insert(
                "fill".into(),
                json!(fill.map(|(start, span)| [start, span])),
            );
            out.insert("until".into(), json!(lyric_rows::sung_until(row, end)));
            out.insert(
                "break".into(),
                json!(row.kind == lyric_rows::RowKind::Interlude),
            );
            out.insert("words".into(), words(&row.text, &row.words, end));
            if let Some(backing) = &row.background {
                out.insert("backing".into(), json!(backing.text.to_string()));
                let sung = words(&backing.text, &backing.words, end);
                out.insert("backing_words".into(), sung);
            }
            Value::Object(out)
        })
        .collect();
    let sources: Vec<&str> = choices.iter().map(|v| v.source.as_str()).collect();
    Ok(json!({
        "sources": sources,
        "source": chosen.source,
        "synced": parsed.synced,
        "rows": shown,
        "searching": searching,
        "can_search": online && web.is_none(),
        "can_save": chosen.source == lyrics_source::WEB
            && !listed.track.is_cue
            && !has_sidecar
            && listed.track.local_file().is_some(),
    }))
}

/// Put what the internet had next to the audio file. Android may refuse that; then the text
/// goes back, to be saved where the listener says.
fn save_lyrics(app: &App, args: &Args) -> Answer {
    let id = args.id("track")?;
    let (_, path) = local_track(app, id)?;
    let repo = app.library.repo();
    let variants = repo.lyrics_variants(id).map_err(text_of)?;
    let found = variants
        .into_iter()
        .find(|variant| variant.source == lyrics_source::WEB && !variant.not_found)
        .ok_or_else(|| strings().lyrics_not_found.to_string())?;
    let file = path.with_extension("lrc");
    if let Err(error) = std::fs::write(&file, &found.text) {
        log::warn!("no .lrc file beside the track: {error}");
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        return Ok(json!({ "name": name, "text": found.text }));
    }
    repo.upsert_lyrics(id, &found.text, lyrics_source::LRC, false)
        .map_err(text_of)?;
    Ok(json!({}))
}

/// Edit a copy, and pour the result into the file it came from. The media store lets the app
/// change a file, but not put another one in its place or next to it.
fn write_through(directory: &Path, file: &Path, edits: &TrackTagEdits) -> anyhow::Result<()> {
    let folder = directory.join("tagging");
    std::fs::create_dir_all(&folder)?;
    let named = |stem: &str| {
        let mut copy = folder.join(stem);
        copy.set_extension(file.extension().unwrap_or_default());
        copy
    };
    let (edited, before) = (named("edited"), named("before"));
    let pour = |from: &Path| -> std::io::Result<()> {
        let mut to = std::fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(file)?;
        std::io::copy(&mut std::fs::File::open(from)?, &mut to)?;
        to.sync_all()
    };
    let done = (|| {
        // Asked first: a refusal must not come after the file was emptied.
        std::fs::OpenOptions::new().write(true).open(file)?;
        std::fs::copy(file, &edited)?;
        tag_writer::write_metadata(&edited, edits)?;
        std::fs::copy(file, &before)?;
        if let Err(error) = pour(&edited) {
            pour(&before)?;
            return Err(error.into());
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&folder);
    done
}

fn raw_tags(rows: Option<&Value>) -> Vec<RawTag> {
    let rows = rows.and_then(Value::as_array);
    rows.into_iter()
        .flatten()
        .filter_map(|row| {
            Some(RawTag {
                key: row.get(0)?.as_str()?.to_string(),
                value: row.get(1)?.as_str()?.to_string(),
            })
        })
        .collect()
}

fn cover_edit(args: &Args) -> Result<CoverEdit, String> {
    match args.maybe_text("cover") {
        None => Ok(CoverEdit::Keep),
        Some("") => Ok(CoverEdit::Remove),
        Some(file) => {
            let bytes =
                std::fs::read(file).map_err(|_| strings().tag_cover_unreadable.to_string())?;
            if tag_writer::cover_bytes_ok(&bytes) {
                Ok(CoverEdit::Replace { bytes })
            } else {
                Err(strings().tag_cover_bad_format.to_string())
            }
        }
    }
}

fn tags(app: &App, action: &str, args: &Args) -> Answer {
    let repo = app.library.repo();
    let filled = |name: &str| {
        let text = args.maybe_text(name).map(str::trim);
        text.filter(|text| !text.is_empty()).map(str::to_string)
    };
    let number = |name: &str| filled(name).and_then(|text| text.parse::<u32>().ok());
    let year = |name: &str| filled(name).and_then(|text| text.parse::<i32>().ok());
    let write = |file: &Path, edits: &TrackTagEdits| write_through(&app.directory, file, edits);
    let playing = app.player.queue().current().map(|entry| entry.track);
    let forget = || {
        app.library.forget();
        // The files have new dates, so the next look at them would read all of them again.
        Ok(Value::Null)
    };
    match action {
        "track" => {
            let id = args.id("track")?;
            let (track, path) = local_track(app, id)?;
            let tags = music_indexer::metadata::read_metadata(&path).map_err(text_of)?;
            let own = tag_writer::read_raw_tags(&path).unwrap_or_default();
            let own: Vec<[String; 2]> = own.into_iter().map(|row| [row.key, row.value]).collect();
            Ok(json!({
                "path": path.to_string_lossy(),
                "cover": track.cover_art_id,
                "locked": if track.is_cue {
                    Some(strings().tag_cue_readonly.to_string())
                } else if playing == Some(id) {
                    Some(strings().tag_playing_readonly.to_string())
                } else {
                    None
                },
                "title": tags.title,
                "artists": tags.artist_names,
                "album": tags.album_title,
                "album_artists": tags.album_artist_names,
                "track_number": tags.track_number,
                "disc_number": tags.disc_number,
                "year": tags.year,
                "genres": tags.genres,
                "raw": own,
                "custom": tag_writer::custom_tags_for(&path).supported(),
            }))
        }
        "album" => {
            let album = args.id("album")?;
            let tracks = repo.tracks_for_album(album).map_err(text_of)?;
            let paths: Vec<&str> = tracks.iter().map(|track| track.path.as_str()).collect();
            let summaries = repo.albums().map_err(text_of)?;
            let summary = summaries.iter().find(|summary| summary.id == album);
            let locked = if tracks.iter().any(|track| track.is_cue) {
                Some(strings().tag_cue_readonly.to_string())
            } else if tracks.iter().any(|track| playing == Some(track.id)) {
                Some(strings().tag_album_playing_readonly.to_string())
            } else {
                None
            };
            Ok(json!({
                "paths": paths,
                "locked": locked,
                "cover": summary.and_then(|summary| summary.cover_art_id),
                "album": summary.map(|summary| summary.title.clone()),
                "album_artists": repo.album_artists(album).map_err(text_of)?,
                "year": summary.and_then(|summary| summary.year),
                "genres": repo.album_genres(album).map_err(text_of)?,
            }))
        }
        "save_track" => {
            let id = args.id("track")?;
            let (_, path) = local_track(app, id)?;
            let before = raw_tags(args.get("raw_before"));
            let after = raw_tags(args.get("raw"));
            let (removed_tags, added_tags) = tag_writer::diff_raw_tags(&before, &after);
            let edits = TrackTagEdits {
                title: filled("title"),
                artists: args.texts("artists"),
                album: filled("album"),
                album_artists: args.texts("album_artists"),
                track_number: number("track_number"),
                disc_number: number("disc_number"),
                year: year("year"),
                release_year: None,
                genres: args.texts("genres"),
                removed_tags,
                added_tags,
                cover: cover_edit(args)?,
            };
            apply_track_tags(repo, id, &path, &edits, &write).map_err(|failure| match failure {
                TagEditFailure::Refused(why) => why.to_string(),
                TagEditFailure::Write(error) | TagEditFailure::Reindex(error) => {
                    strings().tags_save_failed(&error.to_string())
                }
            })?;
            forget()
        }
        "save_album" => {
            let tracks = repo.tracks_for_album(args.id("album")?).map_err(text_of)?;
            let edits = AlbumTagEdits {
                album: filled("title"),
                album_artists: args.texts("album_artists"),
                year: args.get("year").map(|_| year("year")),
                release_year: None,
                genres: args.texts("genres"),
                cover: cover_edit(args)?,
            };
            let saved = apply_album_tags(repo, &tracks, &edits, &write);
            app.library.forget();
            saved
                .map(|written| json!(written))
                .map_err(|(path, error)| strings().tags_save_failed(&format!("{path}: {error}")))
        }
        _ => Err(format!("no such command: tags.{action}")),
    }
}

/// `playlist`, or the liked tracks without one (or with 0).
fn playlist_tracks(app: &App, args: &Args) -> Result<(String, Vec<Track>), String> {
    let repo = app.library.repo();
    match args.maybe_id("playlist").filter(|id| *id != 0) {
        Some(id) => {
            let all = repo.playlists().map_err(text_of)?;
            let name = all.into_iter().find(|p| p.id == id).map(|p| p.name);
            let tracks = repo.tracks_for_playlist(id).map_err(text_of)?;
            Ok((name.unwrap_or_default(), tracks))
        }
        None => {
            let tracks = repo.liked_tracks().map_err(text_of)?;
            Ok((strings().tab_liked.to_string(), tracks))
        }
    }
}

fn write_m3u(app: &App, name: &str, tracks: &[Track]) -> Result<String, String> {
    let ids: Vec<i64> = tracks.iter().map(|track| track.id).collect();
    let artists = app
        .library
        .repo()
        .track_artists_map(&ids)
        .map_err(text_of)?;
    let line = |text: &str| text.replace(['\r', '\n'], " ");
    let mut out = format!("#EXTM3U\n#PLAYLIST:{}\n", line(name));
    for track in tracks {
        let Some(path) = track.local_file() else {
            continue;
        };
        let seconds = track.duration_ms.map_or(-1, |ms| ms / 1_000);
        let artist = artists.get(&track.id).map(|names| names.join(", "));
        let title = match artist.filter(|artist| !artist.is_empty()) {
            Some(artist) => format!("{artist} - {}", track.title),
            None => track.title.clone(),
        };
        out += &format!("#EXTINF:{seconds},{}\n{}\n", line(&title), path.display());
    }
    Ok(out)
}

fn playlist(app: &App, action: &str, args: &Args) -> Answer {
    let repo = app.library.repo();
    match action {
        "create" => {
            let id = repo.create_playlist(args.text("name")?).map_err(text_of)?;
            repo.add_tracks_to_playlist(id, &args.ids("tracks"))
                .map_err(text_of)?;
            return Ok(json!(id));
        }
        "from_queue" => {
            let tracks: Vec<i64> = {
                let queue = app.player.queue();
                let own = queue.entries().iter().map(|entry| entry.track);
                own.filter(|track| *track > 0).collect()
            };
            let id = repo.create_playlist(args.text("name")?).map_err(text_of)?;
            repo.add_tracks_to_playlist(id, &tracks).map_err(text_of)?;
            return Ok(json!(id));
        }
        "export" => {
            let (name, tracks) = playlist_tracks(app, args)?;
            let text = write_m3u(app, &name, &tracks)?;
            return Ok(json!({ "name": name, "text": text }));
        }
        "import" => {
            // What was copied out of another app, read as if it lay where it came from.
            let read = args.paths("files").into_iter().zip(args.paths("places"));
            let read: Vec<_> = read
                .filter_map(|(file, place)| {
                    Some(playlist_file::parse(&std::fs::read(file).ok()?, &place))
                })
                .collect();
            let imported = if read.is_empty() {
                Ok((FilesOutcome::NoPlaylists, Vec::new()))
            } else {
                playlist_files::import_read(repo, read)
            };
            let s = playlist_import_strings();
            return match imported.map_err(text_of)?.0 {
                FilesOutcome::Imported(report) => Ok(json!(s.result(
                    report.playlists,
                    report.added,
                    report.found,
                    report.total
                ))),
                FilesOutcome::NoPlaylists => Err(s.no_files.to_string()),
                FilesOutcome::Failed => Err(s.files_failed.to_string()),
            };
        }
        _ => {}
    }
    let id = args.id("playlist")?;
    match action {
        "rename" => repo.rename_playlist(id, args.text("name")?),
        "delete" => repo.delete_playlist(id),
        "add" => {
            let added = repo.add_tracks_to_playlist(id, &args.ids("tracks"));
            let added = added.map_err(text_of)?;
            follow(&app.library, &app.player, id)?;
            return Ok(json!(added));
        }
        "remove" => repo.remove_track_from_playlist(id, args.id("track")?),
        "move" => repo.move_track_in_playlist(id, args.index("from")?, args.index("to")?),
        "pin" => repo.set_playlist_pinned(id, args.on("on")),
        "group" => repo.set_playlist_group(id, args.maybe_id("group")),
        "cover" => {
            let cover = match args.maybe_text("file") {
                Some(file) => {
                    let s = i18n::playlist_features_strings();
                    let bytes = std::fs::read(file).map_err(|_| s.cover_unreadable.to_string())?;
                    let kept = repo.save_cover_art(&bytes, "", true);
                    Some(kept.map_err(|_| s.cover_bad_format.to_string())?)
                }
                None => None,
            };
            repo.set_playlist_cover(id, cover)
        }
        "appearance" => {
            let all = repo.playlists().map_err(text_of)?;
            let playlist = all.into_iter().find(|playlist| playlist.id == id);
            let playlist = playlist.ok_or_else(|| strings().unknown.to_string())?;
            let spectrum = playlist.spectrum_override.as_deref();
            let spectrum = spectrum.and_then(|text| serde_json::from_str::<Value>(text).ok());
            return Ok(json!({ "theme": playlist.theme_override, "spectrum": spectrum }));
        }
        "set_appearance" => {
            let spectrum = args.get("spectrum").map(Value::to_string);
            let spectrum =
                app_core::playlist_look::PlaylistSpectrumOverride::parse_json(spectrum.as_deref());
            let theme = args.maybe_text("theme");
            repo.set_playlist_appearance(id, theme, spectrum.to_json_opt().as_deref())
        }
        _ => return Err(format!("no such command: playlist.{action}")),
    }
    .map_err(text_of)?;
    if matches!(action, "remove" | "move") {
        follow(&app.library, &app.player, id)?;
    }
    Ok(Value::Null)
}

/// If this playlist is what plays, the queue takes over the change.
pub fn follow(library: &Library, player: &Player, playlist: i64) -> Result<(), String> {
    if player.queue().source().kind != QueueSource::Playlist(playlist) {
        return Ok(());
    }
    let tracks = library
        .repo()
        .tracks_for_playlist(playlist)
        .map_err(text_of)?;
    let tracks: Vec<i64> = tracks
        .iter()
        .filter(|t| t.available)
        .map(|t| t.id)
        .collect();
    player.queue().refresh(&tracks, random_seed());
    Ok(())
}

fn group_of_playlists(app: &App, action: &str, args: &Args) -> Answer {
    let repo = app.library.repo();
    match action {
        "list" => {
            let groups = repo.playlist_groups().map_err(text_of)?;
            // The group of the playlist that is asked for is marked.
            let own = match args.maybe_id("playlist") {
                Some(id) => repo
                    .playlists()
                    .map_err(text_of)?
                    .into_iter()
                    .find(|playlist| playlist.id == id)
                    .and_then(|playlist| playlist.group_id),
                None => None,
            };
            return Ok(groups
                .iter()
                .map(|group| json!([group.id, group.name, own == Some(group.id)]))
                .collect());
        }
        "create" => {
            let group = repo
                .create_playlist_group(args.text("name")?)
                .map_err(text_of)?;
            return Ok(json!(group.id));
        }
        "rename" => repo.rename_playlist_group(args.id("group")?, args.text("name")?),
        "delete" => repo.delete_playlist_group(args.id("group")?),
        _ => return Err(format!("no such command: group.{action}")),
    }
    .map_err(text_of)?;
    Ok(Value::Null)
}

fn merge_tracks(app: &App, playlist: i64) -> Result<Vec<MergeTrackMeta>, String> {
    let repo = app.library.repo();
    let load = || -> music_library::Result<Vec<MergeTrackMeta>> {
        let tracks = repo.tracks_for_playlist(playlist)?;
        let ids: Vec<i64> = tracks.iter().map(|track| track.id).collect();
        let mut artists = repo.track_artists_map(&ids)?;
        let mut album_artists = repo.track_album_artists_map(&ids)?;
        let albums = repo.track_albums_map(&ids)?;
        let mut genres = repo.track_genres_map(&ids)?;
        Ok(tracks
            .into_iter()
            .map(|track| MergeTrackMeta {
                artists: artists.remove(&track.id).unwrap_or_default(),
                album_artists: album_artists.remove(&track.id).unwrap_or_default(),
                album: albums.get(&track.id).cloned(),
                genres: genres.remove(&track.id).unwrap_or_default(),
                source_label: "Local".to_string(),
                format: extract_format(&track.path),
                track,
            })
            .collect())
    };
    load().map_err(text_of)
}

fn merge_filter(args: &Args) -> MergeFilter {
    let set = |name: &str| args.texts(name).into_iter().collect();
    let at = |name: &str| args.index(name).unwrap_or(0);
    let year = |name: &str| {
        args.maybe_text(name)
            .and_then(app_core::playlist_merge::parse_year)
    };
    let length = |name: &str| {
        let text = args.maybe_text(name)?;
        app_core::playlist_merge::parse_duration_secs(text)
    };
    MergeFilter {
        set_mode: *MergeSetMode::ALL
            .get(at("set_mode"))
            .unwrap_or(&MergeSetMode::Union),
        order: *MergeOrder::ALL
            .get(at("order"))
            .unwrap_or(&MergeOrder::PreserveAThenB),
        lossless: *LosslessFilter::ALL
            .get(at("lossless"))
            .unwrap_or(&LosslessFilter::Any),
        deduplicate: !args.on("keep_duplicates"),
        search: args.maybe_text("search").unwrap_or_default().to_string(),
        genres: set("genres"),
        artists: set("artists"),
        albums: set("albums"),
        formats: set("formats"),
        min_year: year("min_year"),
        max_year: year("max_year"),
        min_duration_secs: length("min_length"),
        max_duration_secs: length("max_length"),
        liked_only: args.on("liked_only"),
        available_only: args.on("available_only"),
        ..MergeFilter::default()
    }
}

fn merge(app: &App, action: &str, args: &Args) -> Answer {
    if action == "choices" {
        return Ok(json!({
            "set_mode": MergeSetMode::ALL.map(MergeSetMode::label),
            "order": MergeOrder::ALL.map(MergeOrder::label),
            "lossless": LosslessFilter::ALL.map(LosslessFilter::label),
        }));
    }
    let (a, b) = (args.id("a")?, args.id("b")?);
    let (first, second) = (merge_tracks(app, a)?, merge_tracks(app, b)?);
    let nothing = json!({});
    let filter = merge_filter(&Args(args.get("filter").unwrap_or(&nothing)));
    let overrides = args.get("overrides").and_then(Value::as_object);
    let overrides = overrides
        .into_iter()
        .flatten()
        .filter_map(|(id, on)| Some((id.parse().ok()?, on.as_bool()?)))
        .collect();
    let result = evaluate_merge(&first, &second, &filter, &overrides);
    let repo = app.library.repo();
    match action {
        "preview" => {
            let rows = result
                .visible
                .iter()
                .map(|shown| {
                    let meta = &shown.candidate.meta;
                    let mut row = Row::new(Kind::Track, meta.track.id, meta.track.title.as_str());
                    row.detail = meta.artist_display();
                    row.covers.extend(meta.track.cover_art_id);
                    row.trail = shown.candidate.origin.badge().to_string();
                    if shown.included {
                        row.flags.push(rows::CHOSEN);
                    }
                    row
                })
                .collect();
            let facets = compute_facets(&first, &second);
            let all = repo.playlists().map_err(text_of)?;
            let name = |id| {
                all.iter()
                    .find(|p| p.id == id)
                    .map_or("", |p| p.name.as_str())
            };
            Ok(json!({
                "list": app.library.open_list(rows),
                "selected": result.selected_count,
                "length": playlist_summary::fmt_total(result.total_duration_ms),
                "name": suggested_merge_name(name(a), name(b)),
                "genres": facets.genres,
                "artists": facets.artists,
                "albums": facets.albums,
                "formats": facets.formats,
            }))
        }
        "create" => {
            let gone = if args.on("delete_originals") {
                vec![a, b]
            } else {
                Vec::new()
            };
            let id = repo.create_merged_playlist(
                args.text("name")?,
                &result.selected_track_ids(),
                &gone,
            );
            Ok(json!(id.map_err(text_of)?))
        }
        _ => Err(format!("no such command: merge.{action}")),
    }
}

fn ai(app: &App, action: &str, args: &Args) -> Answer {
    let repo = app.library.repo();
    let s = tools_strings();
    let wishes = args.maybe_text("wishes").unwrap_or_default().trim();
    match action {
        "prompt" => {
            let at = |name: &str| args.index(name).unwrap_or(0);
            let options = PromptOptions {
                mode: *Mode::ALL.get(at("mode")).unwrap_or(&Mode::NewMusic),
                period: *Period::ALL.get(at("period")).unwrap_or(&Period::Month),
                release_window: *Period::ALL.get(at("window")).unwrap_or(&Period::Month),
                count: u32::try_from(at("count")).unwrap_or(ai_prompt::DEFAULT_COUNT),
                detail: *Detail::ALL.get(at("detail")).unwrap_or(&Detail::Medium),
                wishes: wishes.to_string(),
                answer_language: ai_prompt::language_name(i18n::active().code()),
            };
            let since_1970 = SystemTime::now().duration_since(UNIX_EPOCH);
            let now = since_1970.map(|time| time.as_secs()).unwrap_or(0);
            let taste = taste::gather(repo, options.period.cutoff(now)).map_err(text_of)?;
            let prompt = ai_prompt::build_prompt(&taste, &options, now);
            let mut note = s.ai_prompt_size(prompt.chars().count());
            if !taste.has_history() {
                note = format!("{note}\n{}", s.ai_prompt_no_history);
            }
            Ok(json!({ "prompt": prompt, "note": note }))
        }
        "answer" => {
            let listings = repo.track_listings().map_err(text_of)?;
            let index = answer::TrackIndex::new(&listings);
            let parsed = answer::parse_answer(args.text("text")?, &index);
            if parsed.track_ids.is_empty() {
                return Ok(json!({
                    "note": s.ai_answer_nothing_found.to_string(),
                    "missing": parsed.missing,
                }));
            }
            let given = [args.maybe_text("name").unwrap_or_default().trim(), wishes];
            let mut name = match given.into_iter().find(|name| !name.is_empty()) {
                Some(name) => name.replace('\n', " "),
                None => s.ai_answer_default_name.to_string(),
            };
            if name.chars().count() > NAME_MAX_CHARS {
                let cut: String = name.chars().take(NAME_MAX_CHARS).collect();
                name = format!("{}…", cut.trim_end());
            }
            let id = repo.create_playlist(&name).map_err(text_of)?;
            repo.add_tracks_to_playlist(id, &parsed.track_ids)
                .map_err(text_of)?;
            let total = parsed.track_ids.len() + parsed.missing.len();
            Ok(json!({
                "playlist": id,
                "name": name,
                "note": s.ai_answer_created(&name, parsed.track_ids.len(), total),
                "missing": parsed.missing,
            }))
        }
        _ => Err(format!("no such command: ai.{action}")),
    }
}

pub fn skip_text(skip: &plan::Skip) -> String {
    use plan::Skip;
    let s = tools_strings();
    match skip {
        Skip::NoName => s.covers_skip_no_name.to_string(),
        Skip::SharedFolder => s.covers_skip_shared.to_string(),
        Skip::Scattered => s.covers_skip_scattered.to_string(),
        Skip::CoverExists(name) => s.covers_skip_cover_exists(name),
        Skip::ImageExists(name) => s.covers_skip_image_exists(name),
        Skip::ReadOnly => i18n::android_strings().only_music_here.to_string(),
        Skip::NotFound => s.covers_skip_not_found.to_string(),
        Skip::SearchFailed(error) => s.covers_skip_search_failed(error),
        Skip::DownloadFailed(error) => s.covers_skip_download_failed(error),
        Skip::BadImage => s.covers_skip_bad_image.to_string(),
        Skip::WriteFailed(error) => s.covers_skip_write_failed(error),
    }
}

/// Put a picture next to an album's files as `cover.jpg`.
fn save_cover(app: &App, args: &Args) -> Answer {
    let album = args.id("album")?;
    let repo = app.library.repo();
    let bytes = std::fs::read(args.text("file")?).map_err(text_of)?;
    let plan = cover_plan(repo, Some(album))?;
    if let Some((_, skip)) = plan.skipped.first() {
        return Err(skip_text(skip));
    }
    let Some(job) = plan.jobs.first() else {
        return Err(skip_text(&plan::Skip::NotFound));
    };
    let written = put_cover(&app.library, job, &bytes).map_err(|skip| skip_text(&skip))?;
    app.library.forget();
    Ok(json!(written.to_string_lossy()))
}

/// Where covers could be put: for one album, or all without any.
pub fn cover_plan(repo: &SqliteLibrary, album: Option<i64>) -> Result<plan::Plan, String> {
    let mut albums = repo.albums().map_err(text_of)?;
    albums.retain(|summary| album.is_none_or(|album| summary.id == album));
    let all = repo.all_tracks().map_err(text_of)?;
    Ok(plan::plan(&albums, &all))
}

/// Write the picture and let the album's tracks have it.
pub fn put_cover(library: &Library, job: &plan::Job, bytes: &[u8]) -> Result<PathBuf, plan::Skip> {
    let written = folder::validate(bytes)
        .and_then(|extension| folder::write(&job.folder, bytes, extension))?;
    let repo = library.repo();
    let failed = |error: String| plan::Skip::WriteFailed(error);
    let tracks = repo
        .tracks_for_album(job.album.album_id)
        .map_err(|error| failed(error.to_string()))?;
    for track in tracks.iter().filter(|track| !track.is_cue) {
        if let Some(file) = track.local_file() {
            app_core::tag_edit::reindex_one(repo, track.id, file)
                .map_err(|error| failed(error.to_string()))?;
        }
    }
    music_indexer::ingest::settle_derived_rows(repo, "cover");
    Ok(written)
}

fn equalizer(app: &App, action: &str, args: &Args) -> Answer {
    let folder = app.directory.join("equalizer");
    let current = app.settings.with(|settings| settings.equalizer.clone());
    match action {
        // The response in dB at `points` frequencies, evenly spaced to the ear.
        "curve" => {
            let points = args.index("points")?.clamp(2, 2_000);
            let response = equalizer::Response::new(&current.bands, RATE);
            let curve: Vec<f64> = (0..points)
                .map(|i| 20. * 1_000f64.powf(i as f64 / (points - 1) as f64))
                .map(|hz| (response.db(hz) * 100.).round() / 100.)
                .collect();
            let preamp = equalizer::preamp_db(&current.bands, RATE);
            Ok(json!({ "curve": curve, "preamp": (preamp * 10.).round() / 10. }))
        }
        "profiles" => Ok(json!(eq_profiles::list(&folder))),
        "import" => match equalizer::parse(args.text("text")?) {
            Ok(bands) => Ok(json!(bands)),
            Err(error) => Err(i18n::equalizer_strings().import_failed(
                args.maybe_text("name").unwrap_or_default(),
                &error.to_string(),
            )),
        },
        "export" => Ok(json!(equalizer::write(&current.bands))),
        "save" => {
            let name = eq_profiles::clean_name(args.text("name")?).ok_or("no name")?;
            eq_profiles::write(&folder, &name, &current.bands).map_err(text_of)?;
            Ok(json!(name))
        }
        "load" => Ok(json!(eq_profiles::read(&folder, args.text("name")?)?)),
        "delete" => {
            eq_profiles::delete(&folder, args.text("name")?).map_err(text_of)?;
            Ok(Value::Null)
        }
        _ => Err(format!("no such command: eq.{action}")),
    }
}

fn cast(app: &App, action: &str, args: &Args) -> Answer {
    let casting = &app.casting;
    let number = |name: &str| args.get(name).and_then(Value::as_f64).unwrap_or(1.) as f32;
    match action {
        "state" => return Ok(casting.describe()),
        "search" => casting.search(),
        "end_search" => casting.end_search(),
        "connect" => casting.connect(args.text("device")?, number("volume"))?,
        "volume" => casting.set_volume(number("volume")),
        // From here on for the playback thread.
        "news" => return Ok(casting.news()),
        "take" => return Ok(json!(casting.take())),
        "leave" => casting.leave(),
        _ => return Err(format!("no such command: cast.{action}")),
    }
    Ok(Value::Null)
}

fn timer(app: &App, action: &str, args: &Args) -> Answer {
    let settings = app.settings.with(|settings| settings.sleep_timer);
    let now = args.moment()?;
    let mut timer = lock(&app.timer);
    let minutes = || u32::try_from(args.id("minutes")?).map_err(text_of);
    match action {
        "start" => timer.start(minutes()?, now),
        "track" => timer.start_end_of_track(),
        "extend" => timer.extend(minutes()?, now),
        "cancel" => timer.cancel(settings, now),
        _ => {}
    }
    let tick = timer.tick(settings, now, args.on("playing"));
    app.player.stop_after_track(timer.stops_after_track());
    let (left, status) = timer.label(now);
    Ok(json!({
        "volume": tick.volume,
        "pause": tick.pause,
        "again": tick.again.map(|time| time.as_millis() as u64),
        "left": left,
        "status": status,
    }))
}

/// The queue as a page: what plays, what was queued by hand, and where the rest comes from.
pub fn queue_rows(app: &App) -> music_library::Result<Vec<Row>> {
    let (tracks, position, queued, name) = {
        let queue = app.player.queue();
        let tracks: Vec<i64> = queue.entries().iter().map(|entry| entry.track).collect();
        let name = queue.source().name.clone();
        (tracks, queue.position(), queue.queued(), name)
    };
    let s = track_menu_strings();
    let mut out = Vec::with_capacity(tracks.len() + 2);
    for (at, mut row) in app.library.rows_for(&tracks)?.into_iter().enumerate() {
        if queued > 0 && at == position + 1 {
            out.push(Row::header(s.next_in_queue.clone()));
        }
        if at == position + 1 + queued && (queued > 0 || !name.is_empty()) {
            out.push(Row::header(if name.is_empty() {
                s.next_up.to_string()
            } else {
                format!("{}: {name}", s.next_from)
            }));
        }
        row.key = at.to_string();
        out.push(row);
    }
    Ok(out)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::library::{MediaFile, Scanned, View};
    use crate::prefs::Store;
    use crate::stream::tests::{scratch_dir, write_ramp};
    use std::sync::Arc;

    pub struct Phone {
        /// Leaked: the app is one for the whole process.
        pub app: &'static App,
        pub root: PathBuf,
    }

    impl Phone {
        pub fn new(name: &str, files: &[&str]) -> Self {
            let root = scratch_dir(name);
            let _ = std::fs::remove_dir_all(&root);
            for part in ["app", "private", "cache"] {
                std::fs::create_dir_all(root.join(part)).unwrap();
            }
            let app = root.join("app");
            let phone = Self {
                app: Box::leak(Box::new(
                    App::open(
                        &app,
                        &root.join("private"),
                        &root.join("cache"),
                        Arc::new(Store::open(&app, "{}")),
                    )
                    .unwrap(),
                )),
                root,
            };
            for file in files {
                let path = phone.root.join(file);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                write_ramp(&path, 8_000, 0, 8_000 * 40);
            }
            phone.scan(files);
            phone
        }

        pub fn scan(&self, files: &[&str]) -> Scanned {
            let files = files
                .iter()
                .map(|file| self.root.join(file))
                .map(|path| MediaFile {
                    size: std::fs::metadata(&path).unwrap().len(),
                    path: path.to_string_lossy().into_owned(),
                    modified: 1,
                })
                .collect();
            let root = self.root.to_string_lossy().into_owned();
            self.app.library.scan(&[root], files)
        }

        pub fn call(&self, name: &str, args: Value) -> Value {
            serde_json::from_str(&call(self.app, name, &args.to_string())).unwrap()
        }

        pub fn done(&self, name: &str, args: Value) -> Value {
            let answer = self.call(name, args);
            assert_eq!(answer.get("error"), None, "{name}");
            answer
        }

        pub fn rows(&self, view: &View) -> Vec<Row> {
            self.app.library.rows(view).unwrap()
        }

        pub fn ids(&self) -> Vec<i64> {
            self.rows(&View::Tracks).iter().map(|row| row.id).collect()
        }
    }

    #[test]
    fn a_playlist_goes_out_as_a_file_and_comes_back() {
        let phone = Phone::new("commands-m3u", &["a/one.wav", "a/two.wav"]);
        let ids = phone.ids();
        let made = phone.done("playlist.create", json!({"name": "Mix", "tracks": ids}));
        phone.done(
            "playlist.move",
            json!({"playlist": made, "from": 1, "to": 0}),
        );
        let out = phone.done("playlist.export", json!({"playlist": made}));
        assert_eq!(out["name"], "Mix");
        let file = phone.root.join("elsewhere.m3u8");
        std::fs::write(&file, out["text"].as_str().unwrap()).unwrap();
        phone.done("playlist.rename", json!({"playlist": made, "name": "Old"}));
        phone.done(
            "playlist.import",
            json!({"files": [file], "places": [file]}),
        );
        let lists = phone.rows(&View::Playlists(String::new()));
        let back = lists.iter().find(|row| row.title == "Mix").unwrap();
        let tracks = phone.rows(&View::Playlist(back.id));
        assert_eq!(
            tracks.iter().map(|r| r.id).collect::<Vec<_>>(),
            [ids[1], ids[0]]
        );
    }

    #[test]
    fn groups_fold_and_pins_come_first() {
        let phone = Phone::new("commands-groups", &["one.wav"]);
        let ids: Vec<Value> = ["a", "b", "c"]
            .iter()
            .map(|name| phone.done("playlist.create", json!({"name": name})))
            .collect();
        let group = phone.done("group.create", json!({"name": "Fold"}));
        phone.done(
            "playlist.group",
            json!({"playlist": ids[0], "group": group}),
        );
        let own = |playlist: &Value| {
            phone.done("group.list", json!({"playlist": playlist}))[0][2].clone()
        };
        assert_eq!((own(&ids[0]), own(&ids[1])), (json!(true), json!(false)));
        phone.done("playlist.pin", json!({"playlist": ids[2], "on": true}));
        let titles = || -> Vec<String> {
            let rows = phone.rows(&View::Playlists(String::new()));
            rows.into_iter().map(|row| row.title).collect()
        };
        assert_eq!(titles(), ["c", "Fold", "a", "b"]);
        phone
            .app
            .settings
            .set("collapsed_playlist_groups", json!([group]));
        assert_eq!(titles(), ["c", "Fold", "b"]);
    }

    #[test]
    fn tags_are_written_into_the_file_and_shown() {
        let phone = Phone::new("commands-tags", &["a/one.wav", "a/two.wav"]);
        let id = phone.ids()[0];
        let before = phone.done("tags.track", json!({"track": id}));
        assert_eq!(before["locked"], Value::Null);
        phone.done(
            "tags.save_track",
            json!({
                "track": id, "title": "Neu", "artists": ["Wer"], "album": "Platte",
                "album_artists": ["Wer"], "track_number": "3", "year": "1999",
                "genres": ["Dub"], "raw_before": before["raw"], "raw": before["raw"],
            }),
        );
        let after = phone.done("tags.track", json!({"track": id}));
        assert_eq!(
            (&after["title"], &after["year"]),
            (&json!("Neu"), &json!(1999))
        );
        let album = phone
            .rows(&View::Albums)
            .into_iter()
            .find(|a| a.title == "Platte");
        let album = album.unwrap().id;
        assert_eq!(phone.rows(&View::Genres)[0].title, "Dub");
        assert!(
            phone.done("details", json!({"track": id}))["rows"]
                .to_string()
                .contains("PCM")
        );

        phone.done(
            "tags.save_album",
            json!({"album": album, "title": "x", "album_artists": ["Wer"], "year": "2001", "genres": []}),
        );
        assert_eq!(phone.done("tags.track", json!({"track": id}))["year"], 2001);
        assert!(!phone.app.directory.join("tagging").exists());
    }

    #[test]
    fn what_plays_is_not_rewritten() {
        let phone = Phone::new("commands-locked", &["one.wav"]);
        let ids = phone.ids();
        let source = crate::queue::Source::default();
        phone.app.player.queue().replace(&ids, 0, false, source);
        let tags = phone.done("tags.track", json!({"track": ids[0]}));
        assert!(tags["locked"].is_string());
    }

    #[test]
    fn lyrics_next_to_the_file_are_timed_in_java_offsets() {
        let phone = Phone::new("commands-lyrics", &["one.wav"]);
        let words = "[00:01.00]<00:01.00>𝄞é <00:02.00>zwei\n[00:05.00]Ende";
        std::fs::write(phone.root.join("one.lrc"), words).unwrap();
        let lyrics = phone.done("lyrics", json!({"track": phone.ids()[0]}));
        assert_eq!(
            (&lyrics["source"], &lyrics["synced"]),
            (&json!("lrc"), &json!(true))
        );
        assert_eq!(lyrics["rows"][0]["words"][1][0], 4);
        assert_eq!(lyrics["rows"][0]["words"][0][3], 2_000);
    }

    #[test]
    fn listening_becomes_history_and_a_prompt() {
        let phone = Phone::new("commands-ai", &["one.wav"]);
        let id = phone.ids()[0];
        let tags = json!({"track": id, "title": "Song", "artists": ["Band"], "genres": []});
        phone.done("tags.save_track", tags);
        let options = json!({"mode": 2, "period": 3, "count": 10, "detail": 0, "wishes": "calm"});
        let prompt = phone.done("ai.prompt", options.clone());
        assert!(
            prompt["note"]
                .as_str()
                .unwrap()
                .contains("No listening history")
        );
        let play = music_library::models::NewPlay {
            track_id: Some(id),
            artist: "Band".into(),
            title: "Song".into(),
            album: None,
            album_artist: None,
            track_number: None,
            duration_secs: Some(40),
            played_secs: Some(30),
            started_at: 1_000,
            qualified: true,
        };
        phone.app.library.repo().record_play(&play, &[]).unwrap();
        let prompt = phone.done("ai.prompt", options);
        assert!(prompt["prompt"].as_str().unwrap().contains("Band — Song"));
        assert!(
            !prompt["note"]
                .as_str()
                .unwrap()
                .contains("No listening history")
        );

        let text = "```\nBand — Song\nNobody — Nothing\n```";
        let made = phone.done("ai.answer", json!({"text": text, "wishes": "calm"}));
        assert_eq!(
            (&made["name"], &made["missing"]),
            (&json!("calm"), &json!(["Nobody — Nothing"]))
        );
    }

    #[test]
    fn two_playlists_become_one() {
        let phone = Phone::new("commands-merge", &["one.wav", "two.wav", "three.wav"]);
        let ids = phone.ids();
        let a = phone.done("playlist.create", json!({"name": "A", "tracks": &ids[..2]}));
        let b = phone.done("playlist.create", json!({"name": "B", "tracks": &ids[1..]}));
        let left_out = ids[0].to_string();
        let args = json!({"a": a, "b": b, "overrides": {left_out: false}, "name": "AB"});
        let preview = phone.done("merge.preview", args.clone());
        assert_eq!(preview["selected"], 2);
        let rows = phone.app.library.list(preview["list"].as_i64().unwrap());
        assert_eq!(
            rows.iter()
                .filter(|r| r.flags.contains(rows::CHOSEN))
                .count(),
            2
        );
        let made = phone.done("merge.create", args).as_i64().unwrap();
        assert_eq!(phone.rows(&View::Playlist(made)).len(), 2);
    }

    #[test]
    fn the_queue_page_says_where_things_come_from() {
        let phone = Phone::new("commands-queue", &["1.wav", "2.wav", "3.wav"]);
        let ids = phone.ids();
        let source = crate::queue::Source {
            name: "Mix".into(),
            ..Default::default()
        };
        phone
            .app
            .player
            .queue()
            .replace(&ids[..2], 0, false, source);
        phone.app.player.queue().enqueue(&ids[2..], true, false);
        let rows = queue_rows(phone.app).unwrap();
        let shown: Vec<&str> = rows.iter().map(|row| row.title.as_str()).collect();
        assert_eq!(shown[1], "Next in queue");
        assert_eq!(shown[3], "Next from: Mix");
        assert_eq!((rows[2].id, rows[2].key.as_str()), (ids[2], "1"));
    }

    #[test]
    fn the_equalizer_reads_and_writes_profiles() {
        let phone = Phone::new("commands-eq", &["1.wav"]);
        let text = "Preamp: -6 dB\nFilter 1: ON PK Fc 1000 Hz Gain 6 dB Q 1";
        let bands = phone.done("eq.import", json!({"text": text, "name": "x"}));
        phone
            .app
            .settings
            .set("equalizer", json!({"enabled": true, "bands": bands}));
        let curve = phone.done("eq.curve", json!({"points": 3}));
        assert_eq!(curve["preamp"], -6.);
        phone.done("eq.save", json!({"name": "Mine"}));
        assert_eq!(phone.done("eq.profiles", json!({})), json!(["Mine"]));
        assert_eq!(phone.done("eq.load", json!({"name": "Mine"})), bands);
        assert!(phone.call("eq.import", json!({"text": "?"}))["error"].is_string());
    }

    #[test]
    fn a_cover_is_saved_next_to_the_files() {
        let phone = Phone::new("commands-cover", &["a/one.wav"]);
        let id = phone.ids()[0];
        let tags = json!({"track": id, "title": "S", "artists": ["B"], "album": "P", "album_artists": ["B"], "genres": []});
        phone.done("tags.save_track", tags);
        let picture = phone.root.join("picked");
        image::RgbImage::new(300, 300)
            .save_with_format(&picture, image::ImageFormat::Png)
            .unwrap();
        let album = phone.rows(&View::Coverless)[0].id;
        phone.done("covers", json!({"album": album, "file": picture}));
        assert!(phone.root.join("a/cover.png").exists());
        assert!(phone.rows(&View::Coverless).is_empty());
    }

    #[test]
    fn the_look_follows_the_playing_playlist() {
        let phone = Phone::new("commands-look", &["one.wav"]);
        let list = phone.done(
            "playlist.create",
            json!({"name": "A", "tracks": phone.ids()}),
        );
        let own = json!({"playlist": list, "theme": "Ayu Dark", "spectrum": {"style": "zones"}});
        phone.done("playlist.set_appearance", own);
        let source = crate::queue::Source {
            kind: QueueSource::Playlist(list.as_i64().unwrap()),
            name: "A".into(),
        };
        phone
            .app
            .player
            .queue()
            .replace(&phone.ids(), 0, false, source);
        let calm = phone.done("look", json!({"dark": false}));
        let live = phone.done("look", json!({"dark": false, "playing": true}));
        assert_eq!(
            (&calm["dark"], &live["dark"]),
            (&json!(false), &json!(true))
        );
        assert_eq!(live["spectrum"]["style"], "zones");
        assert_eq!(live["colors"].as_array().unwrap().len(), 16);
    }

    #[test]
    fn a_sent_file_plays_without_joining_the_library() {
        let phone = Phone::new("commands-guest", &["one.wav"]);
        let sent = phone.root.join("sent.wav");
        write_ramp(&sent, 8_000, 0, 8_000);
        let known = phone.root.join("one.wav");
        let ids = phone.done("welcome", json!({"files": [sent, known]}));
        assert_eq!(ids, json!([-1, phone.ids()[0]]));
        assert_eq!(phone.ids().len(), 1);
        assert_eq!(phone.app.library.rows_for(&[-1]).unwrap()[0].title, "sent");
    }

    #[test]
    fn the_graph_of_a_track_is_made_once() {
        let phone = Phone::new("commands-graph", &["one.wav"]);
        let id = phone.ids()[0];
        let graph = phone.done("graph", json!({"track": id}));
        let cells = graph["cells"].as_str().unwrap().len() as u64;
        assert_eq!(
            cells,
            2 * graph["slices"].as_u64().unwrap() * graph["bands"].as_u64().unwrap()
        );
        assert_eq!(phone.done("graph", json!({"track": id})), graph);
    }

    /// The Java half asks for its strings by name, which no compiler checks.
    #[test]
    fn every_string_the_views_ask_for_exists() {
        let views = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../android/app/src/main/java/io/github/codepls302/pawse");
        let is_name = |text: &str| {
            !text.is_empty()
                && text
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || "_.0123456789".contains(c))
        };
        let tables = [
            "android",
            "bit_perfect",
            "cast",
            "phone",
            "similar",
            "crossfade",
            "equalizer",
            "import",
            "normalization",
            "playlist",
        ]
        .into_iter()
        .chain(["spectrum", "tools", "track", "track_spectrum", "view"]);
        let tables: Vec<_> = tables.collect();
        let (mut seen, mut missing) = (0, Vec::new());
        for file in std::fs::read_dir(views).unwrap() {
            let source = std::fs::read_to_string(file.unwrap().path()).unwrap();
            for line in source.lines() {
                // Every other piece between quotes is a literal.
                let pieces: Vec<_> = line.split('"').collect();
                for (before, name) in pieces.iter().zip(&pieces[1..]).step_by(2) {
                    let table = name.split_once('.').map(|(table, _)| table);
                    let asked =
                        before.ends_with("tr(") || table.is_some_and(|t| tables.contains(&t));
                    let command = ["call(", "callSlowly(", "edit("];
                    let command = command.iter().any(|call| before.ends_with(call));
                    if !asked
                        || command
                        || !is_name(name)
                        || name.ends_with(['.', '_'])
                        || name.ends_with(".txt")
                    {
                        continue;
                    }
                    seen += 1;
                    if i18n::text(name).is_none() {
                        missing.push((*name).to_owned());
                    }
                }
            }
        }
        assert!(seen > 300, "{seen}");
        assert_eq!(missing, Vec::<String>::new());
    }
}
