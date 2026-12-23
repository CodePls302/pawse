//! The JNI surface: `Native.java` declares the other half of every function here.
//!
//! The only module where unsafe code is allowed. It is needed for three things: exporting
//! symbols, writing audio straight into the output's direct buffer, and calling the system
//! log. Objects never cross as pointers. The app is one process-wide [`App`], lists go by
//! handle, and everything else is copied. A panic is caught at this boundary by `with_env`
//! (which is why the Android profile unwinds rather than aborts), logged, and turned into
//! the type's default value.
#![allow(unsafe_code)]

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use equalizer::{Band, Kind as BandKind};
use jni::errors::{Error, LogErrorAndDefault};
use jni::objects::{JByteArray, JByteBuffer, JClass, JFloatArray, JLongArray, JString};
use jni::sys::{jboolean, jfloat, jint, jlong};
use jni::{Env, EnvUnowned, jni_mangle};
use music_library::{AllTracksSort, LibraryRepository};

use crate::library::{Library, MediaFile, Scanned, View};
use crate::player::{Player, Rendered};
use crate::queue::{Queue, Repeat};
use crate::rows::{Kind, Row, SEPARATOR};

const RECORD: char = '\u{1e}';
/// Centre of the first equalizer slider; each next one is an octave up.
const LOWEST_BAND_HZ: f64 = 31.25;

struct App {
    library: Arc<Library>,
    player: Player,
    session: PathBuf,
}

static APP: OnceLock<App> = OnceLock::new();

fn app() -> Result<&'static App, Error> {
    APP.get()
        .ok_or_else(|| Error::ParseFailed("the library is not open yet".into()))
}

fn stored<T: Default>(result: music_library::Result<T>) -> T {
    result.unwrap_or_else(|error| {
        log::error!("library: {error}");
        T::default()
    })
}

/// Run a native method's body against the app; errors and panics give the default value.
fn with<'local, T: Default + 'local>(
    mut env: EnvUnowned<'local>,
    body: impl FnOnce(&mut Env<'local>, &'static App) -> Result<T, Error>,
) -> T {
    env.with_env(|env| body(env, app()?))
        .resolve::<LogErrorAndDefault>()
}

fn head(value: jlong) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

fn track_ids(rows: &[Row]) -> impl Iterator<Item = i64> + '_ {
    rows.iter()
        .filter(|row| row.kind == Kind::Track)
        .map(|row| row.id)
}

#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn open<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    directory: JString<'local>,
) -> jboolean {
    env.with_env(|env| -> Result<jboolean, Error> {
        if APP.get().is_some() {
            return Ok(true);
        }
        #[cfg(target_os = "android")]
        logcat::init();
        let directory = PathBuf::from(directory.try_to_string(env)?);
        let library = match Library::open(&directory.join("library.db")) {
            Ok(library) => Arc::new(library),
            Err(error) => {
                log::error!("cannot open the library: {error}");
                return Ok(false);
            }
        };
        let files = Arc::clone(&library);
        let player = Player::new(Box::new(move |id| files.track_file(id)));
        let session = directory.join("session");
        if let Ok(saved) = std::fs::read_to_string(&session)
            && let Some((queue, position)) = saved.split_once('\n')
            && let Some(queue) = Queue::restore(queue)
        {
            *player.queue() = queue;
            player.unload(position.trim().parse().unwrap_or(0));
        }
        Ok(APP
            .set(App {
                library,
                player,
                session,
            })
            .is_ok())
    })
    .resolve::<LogErrorAndDefault>()
}

#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn save<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    position_ms: jlong,
) {
    with(env, |_, app| {
        let text = format!("{}\n{}", app.player.queue().save(), head(position_ms));
        let fresh = app.session.with_extension("new");
        if let Err(error) =
            std::fs::write(&fresh, text).and_then(|()| std::fs::rename(&fresh, &app.session))
        {
            log::warn!("cannot save the queue: {error}");
        }
        Ok(())
    });
}

/// `files` holds `path␟modified␟size␞` records. Returns 0 unchanged, 1 changed, -1 failed.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn scan<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    roots: JString<'local>,
    files: JString<'local>,
) -> jint {
    with(env, |env, app| {
        let roots = roots.try_to_string(env)?;
        let roots: Vec<String> = roots
            .split(RECORD)
            .filter(|root| !root.is_empty())
            .map(str::to_string)
            .collect();
        let files = files
            .try_to_string(env)?
            .split(RECORD)
            .filter_map(|record| {
                let mut fields = record.split(SEPARATOR);
                Some(MediaFile {
                    path: fields.next().filter(|path| !path.is_empty())?.to_string(),
                    modified: fields.next()?.parse().ok()?,
                    size: fields.next()?.parse().ok()?,
                })
            })
            .collect();
        Ok(match app.library.scan(&roots, files) {
            Scanned::Unchanged => 0,
            Scanned::Failed => -1,
            Scanned::Changed => {
                if let Ok(known) = app.library.known_tracks() {
                    app.player.queue().retain(|track| known.contains(&track));
                }
                1
            }
        })
    })
}

#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn scan_progress<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
) -> jint {
    with(env, |_, app| Ok(app.library.progress() as jint))
}

#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn list<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    view: jint,
    argument: jlong,
    query: JString<'local>,
) -> jlong {
    with(env, |env, app| {
        let view = match view {
            0 => View::Tracks(match argument {
                1 => AllTracksSort::Artist,
                2 => AllTracksSort::Album,
                3 => AllTracksSort::DateAdded,
                _ => AllTracksSort::Title,
            }),
            1 => View::Albums,
            2 => View::Artists,
            3 => View::Playlists,
            4 => View::Album(argument),
            5 => View::Artist(argument),
            6 => View::Playlist(argument),
            7 => View::Liked,
            _ => View::Search(query.try_to_string(env)?),
        };
        Ok(app.library.open_list(stored(app.library.rows(&view))))
    })
}

#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn queue_list<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
) -> jlong {
    with(env, |_, app| {
        let tracks: Vec<i64> = {
            let queue = app.player.queue();
            queue.entries().iter().map(|entry| entry.track).collect()
        };
        Ok(app.library.open_list(stored(app.library.rows_for(&tracks))))
    })
}

#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn count<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    list: jlong,
) -> jint {
    with(env, |_, app| Ok(app.library.list(list).len() as jint))
}

#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn row<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    list: jlong,
    index: jint,
) -> JString<'local> {
    with(env, |env, app| {
        let list = app.library.list(list);
        match usize::try_from(index).ok().and_then(|i| list.get(i)) {
            Some(row) => JString::from_str(env, row.encode()),
            None => Ok(JString::default()),
        }
    })
}

#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn close<'local>(env: EnvUnowned<'local>, _class: JClass<'local>, list: jlong) {
    with(env, |_, app| {
        app.library.close_list(list);
        Ok(())
    });
}

/// Replace the queue with a list's tracks. `index` is a row, or -1 for no particular one.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn play<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    list: jlong,
    index: jint,
    shuffle: jboolean,
) -> jboolean {
    with(env, |_, app| {
        let rows = app.library.list(list);
        let tracks: Vec<i64> = track_ids(&rows).collect();
        if tracks.is_empty() {
            return Ok(false);
        }
        let start = match usize::try_from(index) {
            Ok(index) => track_ids(&rows[..index.min(rows.len())]).count(),
            Err(_) if shuffle => (crate::queue::random_seed() % tracks.len() as u64) as usize,
            Err(_) => 0,
        };
        app.player.queue().replace(&tracks, start, shuffle);
        Ok(true)
    })
}

/// Queue one row of a list, or all of it for `index` -1. Returns how many were queued.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn enqueue<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    list: jlong,
    index: jint,
    next: jboolean,
) -> jint {
    with(env, |_, app| {
        let rows = app.library.list(list);
        let picked = match usize::try_from(index) {
            Ok(index) => rows.get(index..=index).unwrap_or_default(),
            Err(_) => &rows[..],
        };
        let tracks: Vec<i64> = track_ids(picked).collect();
        let mut queue = app.player.queue();
        if next {
            queue.play_next(&tracks);
        } else {
            queue.append(&tracks);
        }
        Ok(tracks.len() as jint)
    })
}

/// 0 select, 1 remove, 2 move `a` to `b`, 3 clear. Returns whether the current track changed.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn edit_queue<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    operation: jint,
    a: jint,
    b: jint,
) -> jboolean {
    with(env, |_, app| {
        let (Ok(a), Ok(b)) = (usize::try_from(a), usize::try_from(b)) else {
            return Ok(false);
        };
        let mut queue = app.player.queue();
        Ok(match operation {
            0 => queue.select(a),
            1 => queue.remove(a),
            2 => {
                queue.move_entry(a, b);
                false
            }
            _ => {
                queue.replace(&[], 0, false);
                true
            }
        })
    })
}

#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn modes<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    shuffle: jboolean,
    repeat: jint,
) {
    with(env, |_, app| {
        app.player.set_modes(shuffle, Repeat::from_code(repeat));
        Ok(())
    });
}

/// Returns `false` if there is nothing further in that direction.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn skip<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    forward: jboolean,
    position_ms: jlong,
) -> jboolean {
    with(env, |_, app| {
        if forward {
            return Ok(app.player.queue().skip_next());
        }
        app.player.skip_previous(head(position_ms));
        Ok(true)
    })
}

/// Load the current track. Returns the sample rate to run the output at, 0 for nothing.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn start<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    at_ms: jlong,
) -> jint {
    with(env, |_, app| {
        Ok(app.player.start(head(at_ms)).unwrap_or(0) as jint)
    })
}

#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn switch_output<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
) -> jint {
    with(env, |_, app| Ok(app.player.switch().unwrap_or(0) as jint))
}

/// Fill a direct buffer in native byte order with stereo `float` frames. Returns the
/// frames written, 0 at the end of the queue, -1 if the output needs another rate.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn render<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    buffer: JByteBuffer<'local>,
) -> jint {
    with(env, |env, app| {
        let address = env.get_direct_buffer_address(&buffer)?;
        let samples = env.get_direct_buffer_capacity(&buffer)? / size_of::<f32>();
        if !address.cast::<f32>().is_aligned() {
            return Err(Error::ParseFailed("misaligned audio buffer".into()));
        }
        // SAFETY: `address` is non-null, aligned, and valid for the buffer's capacity,
        // which JNI guarantees while `buffer` is referenced, i.e. for this whole call.
        // Only the playback thread touches the buffer, and it is in here. Every bit
        // pattern is a valid f32. `samples & !1` keeps to whole stereo frames.
        let out = unsafe { std::slice::from_raw_parts_mut(address.cast::<f32>(), samples & !1) };
        Ok(match app.player.render(out) {
            Rendered::Frames(frames) => frames as jint,
            Rendered::End => 0,
            Rendered::Switch => -1,
        })
    })
}

#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn advance<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    at: jlong,
) -> jboolean {
    with(env, |_, app| Ok(app.player.advance(head(at))))
}

/// Milliseconds until the audible track changes, or -1 if that is not decoded yet.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn next_change<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    at: jlong,
) -> jlong {
    with(env, |_, app| {
        Ok(app
            .player
            .until_change_ms(head(at))
            .map_or(-1, |ms| ms as jlong))
    })
}

#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn stale<'local>(env: EnvUnowned<'local>, _class: JClass<'local>) -> jboolean {
    with(env, |_, app| Ok(app.player.is_stale()))
}

#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn unload<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    position_ms: jlong,
) {
    with(env, |_, app| {
        app.player.unload(head(position_ms));
        Ok(())
    });
}

/// `[track, position ms, queue index, queue length, shuffle, repeat, queue revision, slot]`
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn now<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    at: jlong,
    out: JLongArray<'local>,
) -> jboolean {
    with(env, |env, app| {
        let now = app.player.now(head(at));
        let (shuffle, repeat, revision) = {
            let queue = app.player.queue();
            (queue.is_shuffled(), queue.repeat(), queue.revision())
        };
        let mut state = [0; 8];
        state[4] = jlong::from(shuffle);
        state[5] = jlong::from(repeat.code());
        state[6] = jlong::from(revision);
        if let Some(now) = &now {
            state[0] = now.entry.track;
            state[1] = now.position_ms as jlong;
            state[2] = now.index as jlong;
            state[3] = now.len as jlong;
            state[7] = jlong::from(now.entry.uid);
        }
        out.set_region(env, 0, &state)?;
        Ok(now.is_some())
    })
}

/// A track as a row, with its length in milliseconds as the last field.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn track<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
) -> JString<'local> {
    with(env, |env, app| {
        let mut rows = stored(app.library.rows_for(&[id]));
        let Some(mut row) = rows.pop() else {
            return Ok(JString::default());
        };
        row.trail = app.library.length_ms(id).to_string();
        JString::from_str(env, row.encode())
    })
}

/// What is playing, technically: `96 kHz · 24-bit`.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn format<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    at: jlong,
) -> JString<'local> {
    with(env, |env, app| {
        let line = app
            .player
            .now(head(at))
            .map(|now| now.format.to_string())
            .unwrap_or_default();
        JString::from_str(env, line)
    })
}

#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn take_error<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    with(env, |env, app| match app.player.take_error() {
        Some(error) => JString::from_str(env, error),
        None => Ok(JString::default()),
    })
}

/// `size`: 0 thumbnail, 1 large; 2 takes a track id and returns the untouched picture.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn cover<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
    size: jint,
) -> JByteArray<'local> {
    with(env, |env, app| {
        let bytes = match size {
            2 => app.library.original_cover(id),
            size => app.library.cover(id, size == 1),
        };
        match bytes {
            Some(bytes) => env.byte_array_from_slice(&bytes),
            None => Ok(JByteArray::default()),
        }
    })
}

/// The album (or artist) row a track belongs to.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn related<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    track: jlong,
    artist: jboolean,
) -> JString<'local> {
    with(env, |env, app| {
        match stored(app.library.related(track, artist)) {
            Some(row) => JString::from_str(env, row.encode()),
            None => Ok(JString::default()),
        }
    })
}

#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn liked<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    track: jlong,
) -> jboolean {
    with(env, |_, app| {
        Ok(stored(app.library.repo().track(track)).is_some_and(|track| track.liked))
    })
}

#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn like<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    track: jlong,
    on: jboolean,
) {
    with(env, |_, app| {
        stored(app.library.repo().set_liked(track, on));
        Ok(())
    });
}

/// 0 create (returns the id), 1 rename, 2 delete, 3 add a track, 4 remove a track.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn edit_playlist<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    operation: jint,
    playlist: jlong,
    track: jlong,
    name: JString<'local>,
) -> jlong {
    with(env, |env, app| {
        let repo = app.library.repo();
        match operation {
            0 => return Ok(stored(repo.create_playlist(&name.try_to_string(env)?))),
            1 => stored(repo.rename_playlist(playlist, &name.try_to_string(env)?)),
            2 => stored(repo.delete_playlist(playlist)),
            3 => stored(repo.add_track_to_playlist(playlist, track)),
            _ => stored(repo.remove_track_from_playlist(playlist, track)),
        }
        Ok(playlist)
    })
}

/// One gain in dB per octave band from 31 Hz up; an empty array switches it off.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn equalizer<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    gains: JFloatArray<'local>,
) {
    with(env, |env, app| {
        let mut values = vec![0.0; gains.len(env)?];
        gains.get_region(env, 0, &mut values)?;
        let bands: Vec<Band> = values
            .iter()
            .enumerate()
            .map(|(octave, &gain)| {
                let hz = LOWEST_BAND_HZ * f64::from(1u32 << octave.min(16));
                Band::new(
                    BandKind::Peak,
                    hz,
                    f64::from(gain),
                    std::f64::consts::SQRT_2,
                )
                .clamped()
            })
            .collect();
        app.player
            .equalizer()
            .set((!bands.is_empty()).then_some(bands));
        Ok(())
    });
}

#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn normalize<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    on: jboolean,
) {
    with(env, |_, app| {
        app.player.normalize(on);
        Ok(())
    });
}

#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn watch_spectrum<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    on: jboolean,
) {
    with(env, |_, app| {
        app.player.set_tapping(on);
        Ok(())
    });
}

/// Levels then peaks in dB. Pass -1 for `at` while paused. `false` once nothing moves.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn spectrum<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    at: jlong,
    seconds: jfloat,
    out: JFloatArray<'local>,
) -> jboolean {
    with(env, |env, app| {
        let mut values = vec![0.0; out.len(env)?];
        let moving = app
            .player
            .spectrum(u64::try_from(at).ok(), seconds, &mut values);
        out.set_region(env, 0, &values)?;
        Ok(moving)
    })
}

#[cfg(target_os = "android")]
mod logcat {
    use std::ffi::{CString, c_char, c_int};

    use log::{Level, LevelFilter, Log, Metadata, Record};

    #[link(name = "log")]
    unsafe extern "C" {
        fn __android_log_write(priority: c_int, tag: *const c_char, text: *const c_char) -> c_int;
    }

    struct Logcat;

    impl Log for Logcat {
        fn enabled(&self, _: &Metadata) -> bool {
            true
        }

        fn log(&self, record: &Record) {
            let priority = match record.level() {
                Level::Error => 6,
                Level::Warn => 5,
                Level::Info => 4,
                Level::Debug | Level::Trace => 3,
            };
            let Ok(text) = CString::new(record.args().to_string().replace('\0', " ")) else {
                return;
            };
            // SAFETY: both pointers are NUL-terminated strings that outlive the call,
            // and the function only reads them.
            unsafe { __android_log_write(priority, c"Pawse".as_ptr(), text.as_ptr()) };
        }

        fn flush(&self) {}
    }

    pub fn init() {
        if log::set_logger(&Logcat).is_ok() {
            log::set_max_level(LevelFilter::Warn);
        }
    }
}
