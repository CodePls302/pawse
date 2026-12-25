//! The JNI surface: `Native.java` declares the other half of every function here.
//!
//! The only module where unsafe code is allowed. It is needed for three things: exporting
//! symbols, writing audio straight into the output's direct buffer, and handing the system log
//! and the certificate checkers what they want. Objects never cross as pointers. The app is one process-wide [`App`], lists go by
//! handle, and everything else is copied. A panic is caught at this boundary by `with_env`
//! (which is why the Android profile unwinds rather than aborts), logged, and turned into
//! the type's default value.
#![allow(unsafe_code)]

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use app_core::queue::QueueSource;
use app_core::settings::{CoverArt3DStyle, NowPlayingDetails};
use jni::errors::{Error, LogErrorAndDefault};
use jni::objects::{
    JByteArray, JByteBuffer, JClass, JFloatArray, JIntArray, JLongArray, JObject, JString,
};
use jni::sys::{jboolean, jfloat, jint, jlong};
use jni::{Env, EnvUnowned, jni_mangle, jni_sig, jni_str};
use music_library::LibraryRepository;

use crate::app::{App, lock, speak};
use crate::art::{self, Touch};
use crate::casting::Order;
use crate::commands;
use crate::events;
use crate::library::{MediaFile, Scanned, View};
use crate::mesh::{FACES, GLYPHS, RECORD};
use crate::network::Link;
use crate::player::{Rendered, Started, Tracks};
use crate::prefs::Store;
use crate::queue::{Source, repeat_code, repeat_from_code};
use crate::rows::{Kind, Row, SEPARATOR};
use crate::visual::Picture;

/// What there is before the library is open: enough to show the first frame.
struct Start {
    directory: PathBuf,
    locale: String,
    settings: Arc<Store>,
}

/// The next audio is still on its way.
const WAITING: jint = -2;
/// The server cannot be reached; `take_error` says why.
const BROKEN: jint = -3;

static START: OnceLock<Start> = OnceLock::new();
static APP: OnceLock<App> = OnceLock::new();

fn started() -> Result<&'static Start, Error> {
    START
        .get()
        .ok_or_else(|| Error::ParseFailed("init was not called".into()))
}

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

fn view_of(code: jint, argument: jlong, text: String) -> View {
    match code {
        0 => View::Tracks,
        1 => View::Albums,
        2 => View::Artists,
        3 => View::Playlists(text),
        4 => View::Album(argument),
        5 => View::Artist(argument),
        6 => View::Playlist(argument),
        7 => View::Liked,
        8 => View::Search(text),
        9 => View::Genres,
        10 => View::Genre(text),
        11 => View::OwnPlaylists,
        12 => View::Coverless,
        _ => View::EveryPlaylist,
    }
}

fn track_ids(rows: &[Row]) -> impl Iterator<Item = i64> + '_ {
    rows.iter()
        .filter(|row| row.kind == Kind::Track)
        .map(|row| row.id)
}

/// Read the settings, choose the language, and return the settings as JSON. `old` is what the
/// first version kept in shared preferences. Quick enough for the main thread.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn init<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    directory: JString<'local>,
    locale: JString<'local>,
    old: JString<'local>,
) -> JString<'local> {
    env.with_env(|env| -> Result<JString<'local>, Error> {
        if START.get().is_none() {
            #[cfg(target_os = "android")]
            logcat::init();
            let directory = PathBuf::from(directory.try_to_string(env)?);
            let settings = Arc::new(Store::open(&directory, &old.try_to_string(env)?));
            let locale = locale.try_to_string(env)?;
            speak(&settings.get().language, &locale);
            let _ = START.set(Start {
                directory,
                locale,
                settings,
            });
        }
        JString::from_str(env, started()?.settings.snapshot())
    })
    .resolve::<LogErrorAndDefault>()
}

/// Change one setting and return it as it was understood. Both ways are JSON.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn set<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    key: JString<'local>,
    value: JString<'local>,
) -> JString<'local> {
    env.with_env(|env| -> Result<JString<'local>, Error> {
        let start = started()?;
        let key = key.try_to_string(env)?;
        let value = serde_json::from_str(&value.try_to_string(env)?).unwrap_or_default();
        let kept = start.settings.set(&key, value);
        if key == "language" {
            speak(&start.settings.get().language, &start.locale);
        }
        if let Some(app) = APP.get() {
            app.apply(&key);
        }
        JString::from_str(env, kept.unwrap_or_default().to_string())
    })
    .resolve::<LogErrorAndDefault>()
}

#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn save_settings<'local>(mut env: EnvUnowned<'local>, _class: JClass<'local>) {
    env.with_env(|_| -> Result<(), Error> {
        started()?.settings.save();
        Ok(())
    })
    .resolve::<LogErrorAndDefault>()
}

/// A string of the interface in the language in use, by the name the desktop has for it.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn text<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    name: JString<'local>,
) -> JString<'local> {
    env.with_env(|env| -> Result<JString<'local>, Error> {
        let name = name.try_to_string(env)?;
        JString::from_str(env, i18n::text(&name).unwrap_or(&name))
    })
    .resolve::<LogErrorAndDefault>()
}

#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn n_tracks<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    count: jint,
) -> JString<'local> {
    env.with_env(|env| -> Result<JString<'local>, Error> {
        JString::from_str(env, i18n::strings().n_tracks(i64::from(count)))
    })
    .resolve::<LogErrorAndDefault>()
}

#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn open<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    private: JString<'local>,
    cache: JString<'local>,
) -> jboolean {
    env.with_env(|env| -> Result<jboolean, Error> {
        if APP.get().is_some() {
            return Ok(true);
        }
        let start = started()?;
        let private = PathBuf::from(private.try_to_string(env)?);
        let cache = PathBuf::from(cache.try_to_string(env)?);
        let settings = Arc::clone(&start.settings);
        match App::open(&start.directory, &private, &cache, settings) {
            Ok(app) => Ok(APP.set(app).is_ok()),
            Err(error) => {
                log::error!("cannot open the library: {error}");
                Ok(false)
            }
        }
    })
    .resolve::<LogErrorAndDefault>()
}

/// Everything online starts here: `key` opens the accounts, `context` lets certificates be
/// checked against the phone's own, and from now on `Native.event` is called. Returns
/// whether there is any server.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn connect<'local>(
    env: EnvUnowned<'local>,
    class: JClass<'local>,
    context: JObject<'local>,
    key: JByteArray<'local>,
) -> jboolean {
    with(env, |env, app| {
        #[cfg(target_os = "android")]
        trust_the_phone(env, &context)?;
        #[cfg(not(target_os = "android"))]
        let _ = context;
        let key = <[u8; secret_store::KEY_LEN]>::try_from(env.convert_byte_array(&key)?);
        let key = key.map_err(|_| Error::ParseFailed("not a key".into()))?;
        secret_store::init_with(key);
        let (vm, class) = (env.get_java_vm()?, env.new_global_ref(class)?);
        events::listen(move |event| {
            let sent = vm.attach_current_thread(|env| -> Result<(), Error> {
                let event = JString::from_str(env, event)?;
                let method = jni_str!("event");
                let signature = jni_sig!((JString) -> void);
                env.call_static_method(&class, method, signature, &[(&event).into()])?;
                Ok(())
            });
            if let Err(error) = sent {
                log::warn!("an event was lost: {error}");
            }
        });
        Ok(app.network.unlock())
    })
}

/// Two versions of the checker come with the two HTTP clients, each with its own JNI crate.
#[cfg(target_os = "android")]
fn trust_the_phone(env: &mut Env, context: &JObject) -> Result<(), Error> {
    let own = env.new_local_ref(context)?;
    verifier_reqwest::android::init_with_env(env, own)?;
    // SAFETY: both pointers are the live ones of this very call and thread. The older crate's
    // types only borrow them: `JNIEnv` has no destructor and `JObject` frees nothing.
    unsafe {
        let old = verifier_ureq_jni::JNIEnv::from_raw(env.get_raw().cast());
        let context = verifier_ureq_jni::objects::JObject::from_raw(context.as_raw().cast());
        old.and_then(|mut old| verifier_ureq::android::init_with_env(&mut old, context))
    }
    .map_err(|error| Error::ParseFailed(error.to_string()))
}

/// 0 no network, 1 one that costs, 2 one that does not.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn network<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    link: jint,
) {
    with(env, |_, app| {
        app.network.set_link(Link::from_code(link));
        Ok(())
    });
}

/// Run one of the commands of `commands.rs`.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn call<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    name: JString<'local>,
    arguments: JString<'local>,
) -> JString<'local> {
    with(env, |env, app| {
        let (name, arguments) = (name.try_to_string(env)?, arguments.try_to_string(env)?);
        JString::from_str(env, commands::call(app, &name, &arguments))
    })
}

#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn save<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    position_ms: jlong,
) {
    with(env, |_, app| {
        app.save_session(head(position_ms));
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
    text: JString<'local>,
) -> jlong {
    with(env, |env, app| {
        let text = text.try_to_string(env)?;
        let rows = stored(app.library.rows(&view_of(view, argument, text)));
        Ok(app.library.open_list(rows))
    })
}

/// What the top of a page says: `title␟subtitle␟detail␟covers␟flags␟tracks`.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn summary<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    view: jint,
    argument: jlong,
    text: JString<'local>,
) -> JString<'local> {
    with(env, |env, app| {
        let text = text.try_to_string(env)?;
        let summary = stored(app.library.summary(&view_of(view, argument, text)));
        let covers: Vec<String> = summary.covers.iter().map(i64::to_string).collect();
        let fields = [
            summary.title,
            summary.subtitle,
            summary.detail,
            covers.join(","),
            summary.flags,
            summary.tracks.to_string(),
        ];
        JString::from_str(env, fields.join(&SEPARATOR.to_string()))
    })
}

/// A list of just these tracks.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn list_of<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    tracks: JLongArray<'local>,
) -> jlong {
    with(env, |env, app| {
        let mut ids = vec![0; tracks.len(env)?];
        tracks.get_region(env, 0, &mut ids)?;
        Ok(app.library.open_list(stored(app.library.rows_for(&ids))))
    })
}

#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn queue_list<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
) -> jlong {
    with(env, |_, app| {
        let rows = stored(commands::queue_rows(app));
        Ok(app.library.open_list(rows))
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

/// Where in a list the section headings are: a grid breaks its lines there.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn headings<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    list: jlong,
) -> JIntArray<'local> {
    with(env, |env, app| {
        let list = app.library.list(list);
        let headings: Vec<jint> = (0..)
            .zip(list.iter())
            .filter(|(_, row)| row.kind == Kind::Header)
            .map(|(at, _)| at)
            .collect();
        let out = env.new_int_array(headings.len())?;
        out.set_region(env, 0, &headings)?;
        Ok(out)
    })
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
/// `kind` says where the list comes from: 1 the playlist `id`, 2 all tracks, 0 elsewhere.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn play<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    list: jlong,
    index: jint,
    shuffle: jboolean,
    kind: jint,
    id: jlong,
    name: JString<'local>,
) -> jboolean {
    with(env, |env, app| {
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
        let source = Source {
            kind: match kind {
                1 => QueueSource::Playlist(id),
                2 => QueueSource::AllTracks,
                _ => QueueSource::Unknown,
            },
            name: name.try_to_string(env)?,
        };
        app.player.queue().replace(&tracks, start, shuffle, source);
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
        let unique = app.settings.with(|settings| settings.queue_deduplication);
        Ok(app.player.queue().enqueue(&tracks, next, unique) as jint)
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
                queue.replace(&[], 0, false, Source::default());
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
        app.player.set_modes(shuffle, repeat_from_code(repeat));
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

fn start_code(started: Started) -> jint {
    match started {
        Started::Rate(rate) => rate as jint,
        Started::Nothing => 0,
        Started::Waiting => WAITING,
        Started::Broken => BROKEN,
    }
}

/// Fill what there is room for on a speaker from a direct buffer of stereo `float` frames,
/// `bytes` of them from `offset` on. Returns the bytes it took.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn cast_write<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    buffer: JByteBuffer<'local>,
    offset: jint,
    bytes: jint,
) -> jint {
    with(env, |env, app| {
        let Some(speaker) = app.casting.speaker() else {
            return Ok(0);
        };
        let address = env.get_direct_buffer_address(&buffer)?.cast::<f32>();
        let all = env.get_direct_buffer_capacity(&buffer)? / size_of::<f32>();
        if !address.is_aligned() {
            return Err(Error::ParseFailed("misaligned audio buffer".into()));
        }
        // SAFETY: as in `render`: the address is non-null, aligned and valid for the buffer's
        // capacity during this call, and only the playback thread, which is in here, uses it.
        let samples = unsafe { std::slice::from_raw_parts(address, all) };
        let first = usize::try_from(offset).unwrap_or(0) / size_of::<f32>();
        let last = first + usize::try_from(bytes).unwrap_or(0) / size_of::<f32>();
        let samples = samples.get(first..last).unwrap_or_default();
        Ok((speaker.write(samples) * 2 * size_of::<f32>()) as jint)
    })
}

/// Turn stereo `float` frames into integers of `width` bytes, from the start of `out` on. Returns
/// the bytes written there.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn pack<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    buffer: JByteBuffer<'local>,
    offset: jint,
    bytes: jint,
    width: jint,
    out: JByteBuffer<'local>,
) -> jint {
    with(env, |env, _| {
        let address = env.get_direct_buffer_address(&buffer)?.cast::<f32>();
        let all = env.get_direct_buffer_capacity(&buffer)? / size_of::<f32>();
        if !address.is_aligned() {
            return Err(Error::ParseFailed("misaligned audio buffer".into()));
        }
        let target = env.get_direct_buffer_address(&out)?;
        let room = env.get_direct_buffer_capacity(&out)?;
        // SAFETY: as in `render`, for two buffers that `Output.java` made and that only the
        // playback thread, which is in here, uses.
        let (samples, target) = unsafe {
            (
                std::slice::from_raw_parts(address, all),
                std::slice::from_raw_parts_mut(target, room),
            )
        };
        let first = usize::try_from(offset).unwrap_or(0) / size_of::<f32>();
        let last = first + usize::try_from(bytes).unwrap_or(0) / size_of::<f32>();
        let samples = samples.get(first..last).unwrap_or_default();
        let width = usize::try_from(width).unwrap_or(4);
        Ok(crate::exact::pack(samples, width, target) as jint)
    })
}

/// The playback head of the device that is played on: frames on a speaker, milliseconds on
/// a renderer.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn cast_head<'local>(env: EnvUnowned<'local>, _class: JClass<'local>) -> jlong {
    with(env, |_, app| Ok(app.casting.head() as jlong))
}

/// 0 play, 1 pause, 2 drop everything, 3 rest.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn cast_order<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    order: jint,
) {
    with(env, |_, app| {
        app.casting.order(Order::from_code(order));
        Ok(())
    });
}

/// Have a renderer play the current track from `at_ms`. `false` for an empty queue.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn cast_load<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    at_ms: jlong,
    playing: jboolean,
) -> jboolean {
    with(env, |_, app| Ok(app.casting.load(head(at_ms), playing)))
}

#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn cast_seek<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    ms: jlong,
) -> jboolean {
    with(env, |_, app| Ok(app.casting.seek(head(ms))))
}

#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn cast_fade<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    factor: jfloat,
) {
    with(env, |_, app| {
        app.casting.fade(factor);
        Ok(())
    });
}

/// Move the queue to what follows. `false` at its end, or if playback is to stop there.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn follow_on<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
) -> jboolean {
    with(env, |_, app| Ok(app.player.follow_on()))
}

/// Load the current track. Returns the sample rate to run the output at, 0 for nothing,
/// [`WAITING`] for the `audio` event that says when to call [`arrive`], or [`BROKEN`].
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn start<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    at_ms: jlong,
) -> jint {
    with(env, |_, app| {
        let started = app.player.start(head(at_ms));
        app.casting.announce();
        Ok(start_code(started))
    })
}

/// Like [`start`], for the track that one waited for.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn arrive<'local>(env: EnvUnowned<'local>, _class: JClass<'local>) -> jint {
    with(env, |_, app| Ok(start_code(app.player.arrive())))
}

/// The server stayed away: keep the place, with everything up to `position_ms` played.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn give_up<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    position_ms: jlong,
) {
    with(env, |_, app| {
        app.player.give_up(head(position_ms));
        Ok(())
    });
}

#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn switch_output<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
) -> jint {
    with(env, |_, app| Ok(app.player.switch().unwrap_or(0) as jint))
}

/// Fill a direct buffer in native byte order with stereo `float` frames. Returns the
/// frames written, 0 at the end of the queue, -1 if the output needs another rate,
/// [`WAITING`] for the `audio` event, or [`BROKEN`].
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
            Rendered::Waiting => WAITING,
            Rendered::Broken => BROKEN,
        })
    })
}

#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn finished<'local>(env: EnvUnowned<'local>, _class: JClass<'local>) {
    with(env, |_, app| {
        app.player.finished();
        Ok(())
    });
}

#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn advance<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    at: jlong,
) -> jboolean {
    with(env, |_, app| {
        let moved = app.player.advance(head(at));
        if moved {
            app.casting.announce();
        }
        Ok(moved)
    })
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

/// `[track, position ms, queue index, queue length, shuffle, repeat, queue revision, slot,
/// made by hand, playlist it came from, coming over the network]`
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn now<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    at: jlong,
    out: JLongArray<'local>,
) -> jboolean {
    with(env, |env, app| {
        let now = app.player.now(head(at));
        let mut state = [0; 11];
        let (shuffle, repeat, revision) = {
            let queue = app.player.queue();
            state[8] = jlong::from(queue.is_custom());
            if let QueueSource::Playlist(id) = queue.source().kind {
                state[9] = id;
            }
            (queue.is_shuffled(), queue.repeat(), queue.revision())
        };
        state[4] = jlong::from(shuffle);
        state[5] = jlong::from(repeat_code(repeat));
        state[6] = jlong::from(revision);
        state[10] = jlong::from(app.player.is_streaming());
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

/// The line below the artist: what is playing technically, as in `96 kHz · 24-bit`, or what
/// the listener wants to see there instead.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn format<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    at: jlong,
) -> JString<'local> {
    with(env, |env, app| {
        let now = app.player.now(head(at));
        let line = now.and_then(|now| match app.settings.with(|s| s.now_playing_details) {
            NowPlayingDetails::Specs => Some(now.format.to_string()),
            NowPlayingDetails::Album => Some(app.library.find(now.entry.track)?.album),
            NowPlayingDetails::Year => {
                let year = app.library.find(now.entry.track)?.track.year?;
                Some(year.to_string())
            }
            NowPlayingDetails::Hidden => None,
        });
        let line = line.unwrap_or_default();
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
        app.library.forget();
        app.network.love(track, on);
        Ok(())
    });
}

/// This track is what is heard from now on, or nothing for 0.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn heard<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    track: jlong,
) {
    with(env, |_, app| {
        if track == 0 {
            app.network.heard_all();
        } else {
            app.network.heard(track);
        }
        Ok(())
    });
}

/// Whether anything can be heard right now.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn hearing<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    on: jboolean,
) {
    with(env, |_, app| {
        app.network.hearing(on);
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

/// Bring the spectrum up to `at`, or -1 while paused. `width` is that of the big one in
/// density-independent pixels, 0 when only small ones show. `false` once nothing moves.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn spectrum<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    at: jlong,
    seconds: jfloat,
    width: jfloat,
) -> jboolean {
    with(env, |_, app| {
        let head = u64::try_from(at).ok();
        Ok(lock(&app.visual).advance(&app.player, head, seconds, width))
    })
}

/// Draw 0 the spectrum, 1 the playing playlist's wave or 2 that at rest into `corners` and
/// `colors`. Returns how many corners there are: more than fit means nothing was copied.
/// `touch` is where a finger is, or -1.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn draw<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    picture: jint,
    width: jfloat,
    height: jfloat,
    density: jfloat,
    touch: jfloat,
    corners: JFloatArray<'local>,
    colors: JIntArray<'local>,
) -> jint {
    with(env, |env, app| {
        let picture = match picture {
            0 => Picture::Spectrum,
            1 => Picture::LiveWave,
            _ => Picture::RestingWave,
        };
        let mut visual = lock(&app.visual);
        visual.draw(
            picture,
            width,
            height,
            density,
            (touch >= 0.).then_some(touch),
        );
        let mesh = &visual.mesh;
        if mesh.colors.len() <= colors.len(env)? && mesh.corners.len() <= corners.len(env)? {
            corners.set_region(env, 0, &mesh.corners)?;
            colors.set_region(env, 0, &mesh.colors)?;
        }
        Ok(mesh.colors.len() as jint)
    })
}

/// The words of what [`draw`] drew last: `face␟size␟colour␟x␟middle␟text␞`.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn labels<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    with(env, |env, app| {
        JString::from_str(env, &lock(&app.visual).mesh.labels)
    })
}

/// Widths of the characters from space to `~` in the three faces, at size 1.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn glyphs<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    widths: JFloatArray<'local>,
) {
    with(env, |env, app| {
        let mut values = vec![0.; widths.len(env)?];
        widths.get_region(env, 0, &mut values)?;
        if values.len() == GLYPHS * FACES {
            lock(&app.visual).mesh.glyphs = values;
        }
        Ok(())
    });
}

/// The glow behind the app, for a screen of this size, as a small picture to stretch.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn glow<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    width: jfloat,
    height: jfloat,
    columns: jint,
    pixels: JIntArray<'local>,
) {
    with(env, |env, app| {
        let mut out = vec![0; pixels.len(env)?];
        let columns = usize::try_from(columns).unwrap_or(1);
        lock(&app.visual).glow(width, height, columns, &mut out);
        pixels.set_region(env, 0, &out)?;
        Ok(())
    });
}

/// A shader of the 3D cover, see [`art::SHADERS`].
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn art_shader<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    which: jint,
) -> JString<'local> {
    with(env, |env, _| {
        let text = usize::try_from(which)
            .ok()
            .and_then(|i| art::SHADERS.get(i));
        JString::from_str(env, text.copied().unwrap_or(""))
    })
}

/// See [`art::model_bytes`].
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn art_model<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    style: jint,
) -> JByteArray<'local> {
    with(env, |env, _| {
        env.byte_array_from_slice(&art::model_bytes(art_style(style)))
    })
}

/// See [`art::cover_bytes`]. No pixels are for no cover.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn art_cover<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    pixels: JIntArray<'local>,
    width: jint,
) -> JByteArray<'local> {
    with(env, |env, app| {
        let mut argb = vec![0; pixels.len(env)?];
        pixels.get_region(env, 0, &mut argb)?;
        let (accent, is_dark) = lock(&app.visual).colors();
        let width = u32::try_from(width).unwrap_or(0);
        env.byte_array_from_slice(&art::cover_bytes(&argb, width, accent, is_dark))
    })
}

/// Move the 3D cover on by `seconds` and fill in the uniforms for a picture of `size` pixels.
/// Returns [`art::MOVING`] and [`art::CHANGED`].
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn art_frame<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    style: jint,
    seconds: jfloat,
    playing: jboolean,
    size: jint,
    globals: JFloatArray<'local>,
) -> jint {
    with(env, |env, app| {
        let mut visual = lock(&app.visual);
        let size = u32::try_from(size).unwrap_or(0);
        let (floats, flags) = visual.art(art_style(style), seconds, playing, size);
        globals.set_region(env, 0, floats)?;
        Ok(flags)
    })
}

/// 0 a finger takes hold, 1 it moved by `x` and `y` in `seconds`, 2 it lets go, 3 back to the
/// front, 4 spin, 5 nobody looks any more.
#[jni_mangle("io.github.codepls302.pawse.Native")]
pub extern "system" fn art_touch<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
    what: jint,
    x: jfloat,
    y: jfloat,
    seconds: jfloat,
) {
    with(env, |_, app| {
        let mut visual = lock(&app.visual);
        match what {
            0 => visual.touch_art(Touch::Begin),
            1 => visual.touch_art(Touch::Drag(x, y, seconds)),
            2 => visual.touch_art(Touch::End),
            3 => visual.touch_art(Touch::Reset),
            4 => visual.touch_art(Touch::Spin),
            _ => visual.drop_art(),
        }
        Ok(())
    });
}

fn art_style(index: jint) -> CoverArt3DStyle {
    usize::try_from(index)
        .ok()
        .and_then(|i| CoverArt3DStyle::ALL.get(i).copied())
        .unwrap_or_default()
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
