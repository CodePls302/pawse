//! The one process-wide app: the library, the player and what the settings do to them.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use app_core::playlist_look::{
    PlaylistSpectrumOverride, resolve_active_playlist_id, resolve_spectrum, resolve_theme,
};
use app_core::settings::{LangChoice, ThemeChoice};
use look::palette::{CoverPalette, palette_from_image};
use look::spectrum_layout::{Placement, placement};
use look::themes::Theme;
use music_library::LibraryRepository;
use online::remote_media::{CacheStore, RemoteMedia};
use serde_json::{Value, json};

use crate::casting::Casting;
use crate::chords::Chords;
use crate::events;
use crate::jobs::Jobs;
use crate::library::Library;
use crate::network::{Connection, Network};
use crate::online_commands::Desk;
use crate::player::Player;
use crate::prefs::{DARK, LIGHT, Store};
use crate::queue::Queue;
use crate::similar::Similar;
use crate::timer::SleepTimer;
use crate::updates::Updates;
use crate::visual::{Visual, shown_style};
use crate::web_remote::WebRemote;

pub struct App {
    pub library: Arc<Library>,
    pub player: Arc<Player>,
    pub network: Arc<Network>,
    pub casting: Arc<Casting>,
    pub similar: Similar,
    pub chords: Chords,
    pub remote: WebRemote,
    pub updates: Updates,
    /// Long jobs: filling the cache, moving an album, looking for covers.
    pub jobs: Jobs,
    pub desk: Desk,
    pub settings: Arc<Store>,
    pub timer: Mutex<SleepTimer>,
    pub visual: Mutex<Visual>,
    /// The palette of the cover seen last: a theme is asked for more often than it changes.
    palette: Mutex<Option<(i64, Option<CoverPalette>)>>,
    pub directory: PathBuf,
}

pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Use the language that was chosen, or the phone's.
pub fn speak(choice: &LangChoice, locale: &str) {
    let lang = match choice {
        LangChoice::System => None,
        LangChoice::Named(code) => i18n::Lang::from_code(code),
    };
    i18n::set_active(lang.unwrap_or_else(|| i18n::Lang::from_locale(locale)));
}

fn theme_of(choice: &ThemeChoice, dark: bool) -> Theme {
    match choice {
        ThemeChoice::System => look::themes::theme(None, dark),
        ThemeChoice::Named(name) if name == LIGHT => look::themes::theme(None, false),
        ThemeChoice::Named(name) if name == DARK => look::themes::theme(None, true),
        ThemeChoice::Named(name) => look::themes::theme(Some(name), dark),
    }
}

/// In the order of `Theme.java`.
fn colors(theme: &Theme) -> Vec<i32> {
    [
        theme.background,
        theme.foreground,
        theme.muted_foreground,
        theme.primary,
        theme.on_primary,
        theme.secondary,
        theme.on_secondary,
        theme.muted,
        theme.border,
        theme.accent,
        theme.on_accent,
        theme.list_active,
        theme.popover,
        theme.on_popover,
        theme.title_bar,
        theme.danger,
    ]
    .iter()
    .map(|color| color.argb() as i32)
    .collect()
}

/// What decides how the app looks right now.
pub struct Scene {
    pub playing: bool,
    /// The phone's dark mode.
    pub dark: bool,
    pub cover: Option<i64>,
    pub still: bool,
}

impl App {
    /// `private` is a folder that stays on this phone, `cache` one the system may empty.
    pub fn open(
        directory: &Path,
        private: &Path,
        cache: &Path,
        settings: Arc<Store>,
    ) -> music_library::Result<Self> {
        online::paths::set(private.to_path_buf(), cache.to_path_buf());
        let media = RemoteMedia::with_cache(CacheStore::in_app_cache(cache));
        let connection = Connection::default();
        let library = Arc::new(Library::open(
            &directory.join("library.db"),
            Arc::clone(&settings),
            media.clone(),
            connection.clone(),
        )?);
        let player = Arc::new(Player::new(library.clone(), Arc::new(events::audio)));
        if let Ok(saved) = std::fs::read_to_string(directory.join("session"))
            && let Some((queue, position)) = saved.split_once('\n')
            && let Some(queue) = Queue::restore(queue)
        {
            *player.queue() = queue;
            player.unload(position.trim().parse().unwrap_or(0));
        }
        let network = Network::new(
            Arc::clone(&library),
            Arc::clone(&player),
            Arc::clone(&settings),
            media,
            connection,
            private,
        );
        let casting = Casting::new(
            Arc::clone(&library),
            Arc::clone(&player),
            Arc::clone(&settings),
        );
        let remote = WebRemote::new(
            Arc::clone(&library),
            Arc::clone(&player),
            Arc::clone(&network),
            Arc::clone(&settings),
        );
        let jobs = Jobs::default();
        let similar = Similar::new(
            Arc::clone(&library),
            Arc::clone(&player),
            Arc::clone(&network),
            Arc::clone(&settings),
            jobs.clone(),
            private,
            cache,
        );
        let chords = Chords::new(jobs.clone(), private);
        let updates = Updates::new(jobs.clone(), cache);
        let app = Self {
            library,
            player,
            network,
            casting,
            similar,
            chords,
            remote,
            updates,
            jobs,
            desk: Desk::default(),
            settings,
            timer: Mutex::default(),
            visual: Mutex::default(),
            palette: Mutex::default(),
            directory: directory.to_path_buf(),
        };
        for key in ["equalizer", "volume_normalization", "crossfade"] {
            app.apply(key);
        }
        Ok(app)
    }

    /// Make a setting that was changed take effect.
    pub fn apply(&self, key: &str) {
        match key {
            "equalizer" => {
                let bands = self.settings.with(|s| s.equalizer.active_bands());
                self.player.equalizer().set(bands);
            }
            "volume_normalization" => {
                self.player
                    .normalize(self.settings.with(|s| s.volume_normalization));
            }
            "crossfade" => self
                .player
                .set_crossfade(self.settings.with(|s| s.crossfade)),
            "network_cache_gb" => self.network.apply_cache_limit(),
            "torrents_enabled" | "torrent_upload" | "torrents_metered" => {
                self.network.apply_torrents();
            }
            "artist_info_from_internet" => {
                self.jobs.stop("artists");
                events::changed("artist");
            }
            "similar_tracks_enabled" if !self.settings.with(|s| s.similar_tracks_enabled) => {
                self.similar.stop();
            }
            "cast_device_volume" => self.casting.apply_volume_mode(),
            "cast_enabled" if !self.settings.with(|s| s.cast_enabled) => self.casting.close(),
            "lyrics_from_internet" => {
                self.network.apply_lyrics();
                self.remote.apply();
            }
            "lyrics_prefer_web" | "artists_grouping" => self.remote.apply(),
            _ => {}
        }
    }

    pub fn save_session(&self, position_ms: u64) {
        let text = format!("{}\n{position_ms}", self.player.queue().save());
        let file = self.directory.join("session");
        let fresh = self.directory.join("session.new");
        if let Err(error) =
            std::fs::write(&fresh, text).and_then(|()| std::fs::rename(&fresh, file))
        {
            log::warn!("cannot save the queue: {error}");
        }
    }

    fn cover_palette(&self, cover: i64) -> Option<CoverPalette> {
        if let Some((id, palette)) = &*lock(&self.palette)
            && *id == cover
        {
            return palette.clone();
        }
        let picture = self.library.cover(cover, false);
        let palette = picture.and_then(|bytes| palette_from_image(&bytes));
        *lock(&self.palette) = Some((cover, palette.clone()));
        palette
    }

    /// The colours and the spectrum in force: the settings, the playing playlist's own ones
    /// over them, and the cover's colours over that. Sets up what draws the spectrum too.
    pub fn look(&self, scene: &Scene) -> Value {
        let settings = self.settings.get();
        let (source, loaded) = {
            let queue = self.player.queue();
            (queue.source().kind, queue.current().is_some())
        };
        let own = resolve_active_playlist_id(source, loaded, scene.playing).and_then(|id| {
            let playlists = self.library.repo().playlists().ok()?;
            playlists.into_iter().find(|playlist| playlist.id == id)
        });
        let own_theme = own
            .as_ref()
            .and_then(|playlist| playlist.theme_override.as_deref())
            .map(ThemeChoice::from_key);
        let own_spectrum = own
            .as_ref()
            .and_then(|playlist| playlist.spectrum_override.as_deref())
            .map(|text| PlaylistSpectrumOverride::parse_json(Some(text)));
        let mut theme = theme_of(
            &resolve_theme(&settings.theme, own_theme.as_ref()),
            scene.dark,
        );
        let palette = scene.cover.and_then(|cover| self.cover_palette(cover));
        if settings.dynamic_theme
            && let Some(palette) = &palette
        {
            theme = theme.adapted(palette);
        }
        let spectrum = resolve_spectrum(settings.spectrum(), own_spectrum.as_ref());
        // Close enough to the brightness of the cover's lower edge, which the curve lies on.
        let luma = palette.map_or(1., |palette| palette.l_median.powf(2.2));
        lock(&self.visual).configure(&spectrum, &theme, luma, scene.still);
        let (slot, block) = match placement(shown_style(spectrum.style, &theme)) {
            Placement::Overlay => ("overlay", None),
            Placement::Below(block) => ("below", Some(block)),
            Placement::Strip(block) => ("strip", Some(block)),
        };
        json!({
            "dark": theme.dark,
            "colors": colors(&theme),
            "spectrum": {
                "visible": spectrum.visible,
                "style": spectrum.style,
                "readout": look::spectrum_paint::shows_readout(spectrum.style),
                "frame_rate": spectrum.frame_rate,
                "slot": slot,
                "gap": block.as_ref().map_or(0., |b| b.gap),
                "min": block.as_ref().map_or(0., |b| b.min),
                "share": block.as_ref().map_or(0., |b| b.share),
                "max": block.as_ref().map_or(0., |b| b.max),
                "backdrop": spectrum.backdrop,
            },
        })
    }
}
