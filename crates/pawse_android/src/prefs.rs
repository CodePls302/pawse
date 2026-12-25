//! The settings: one JSON file, with the desktop's names for everything both apps have.
//!
//! Keys this version does not know are kept as they are, so that going back a version, or
//! adding server accounts in a later one, loses nothing.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use app_core::playlist_look::EffectiveSpectrumSettings;
use app_core::settings::*;
use equalizer::{Band, Kind};
use music_library::{AllTracksSort, ArtistGrouping, GenreSort};
use online::accounts::{PlaylistSyncSettings, TorrentUpload};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

const NETWORK_CACHE_GB_DEFAULT: u32 = 8;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// The page the app opens on, see `Sections` on the Java side.
    pub tab: String,
    pub onboarding_complete: bool,

    pub theme: ThemeChoice,
    pub dynamic_theme: bool,
    pub language: LangChoice,
    pub font_scale: FontScale,
    /// An `AppFont` name, a system family, or `file` for the one that was picked.
    pub app_font: String,
    pub blur_background: BlurBackground,
    pub blur_intensity: f32,
    pub blur_interface_opacity: f32,
    pub show_repeat_shuffle: bool,
    pub show_time_labels: bool,
    pub show_track_duration: bool,
    pub now_playing_details: NowPlayingDetails,
    pub cover_show_artist: bool,
    pub cover_show_progress: bool,
    pub cover_show_controls: bool,
    pub cover_art_3d_enabled: bool,
    pub cover_art_3d_style: CoverArt3DStyle,
    pub full_screen_mode: FullScreenMode,

    pub spectrum_visible: bool,
    pub spectrum_style: SpectrumStyle,
    pub spectrum_color: SpectrumColor,
    pub spectrum_gain: SpectrumGain,
    pub spectrum_tilt: SpectrumTilt,
    pub spectrum_smoothing: SpectrumSmoothing,
    pub spectrum_frame_rate: SpectrumFrameRate,
    pub spectrum_backdrop: bool,
    pub spectrum_backdrop_blur: f32,
    pub spectrum_backdrop_opacity: f32,

    /// Empty for everything on the device.
    pub music_folders: Vec<PathBuf>,
    pub liked_enabled: bool,
    pub playlists_enabled: bool,
    pub genres_enabled: bool,
    pub tools_enabled: bool,
    pub folder_playlists: bool,
    pub collapsed_playlist_groups: Vec<i64>,
    pub albums_layout: LibraryLayout,
    pub albums_sort: AlbumsSort,
    pub albums_sort_desc: bool,
    pub albums_grouped: bool,
    pub albums_show_year: bool,
    pub albums_show_genre: bool,
    pub albums_show_artist: bool,
    pub artists_layout: LibraryLayout,
    pub artists_grouping: ArtistGrouping,
    pub artists_sort: ArtistsSort,
    pub artists_sort_desc: bool,
    pub artists_grouped: bool,
    pub all_tracks_sort: AllTracksSort,
    pub all_tracks_sort_desc: bool,
    pub genres_sort: GenreSort,
    pub genres_sort_desc: bool,
    pub playlists_show_artist: bool,
    pub playlists_show_album: bool,
    pub playlists_show_year: bool,
    pub playlists_show_unavailable: bool,

    pub volume_normalization: bool,
    pub equalizer: EqualizerSettings,
    pub crossfade: CrossfadeSettings,
    pub sleep_timer: SleepTimerSettings,
    pub queue_deduplication: bool,

    pub lyrics_font_size: f32,
    pub lyrics_karaoke_fill: bool,
    pub lyrics_dim_inactive: bool,
    pub lyrics_blur: bool,
    pub lyrics_wave: bool,
    pub lyrics_bold: bool,
    pub lyrics_italic: bool,
    pub lyrics_from_internet: bool,
    #[serde(alias = "lyrics_prefer_lrclib")]
    pub lyrics_prefer_web: bool,

    pub artist_info_from_internet: bool,
    pub network_cache_gb: u32,
    pub playlist_sync: PlaylistSyncSettings,
    pub torrents_enabled: bool,
    pub torrent_upload: TorrentUpload,
    /// Also on a network that is paid for by the megabyte. The desktop knows no such thing.
    pub torrents_metered: bool,

    /// Whether to look for devices to play on when the listener asks where to play.
    pub cast_enabled: bool,
    pub cast_device_volume: bool,

    /// Hand the music to a USB DAC past the mixer, where Android can.
    pub exact_usb: bool,
    pub remote_enabled: bool,
    pub remote_port: u16,

    pub similar_tracks_enabled: bool,
    /// `familiar`, `any` or `new`.
    pub similar_familiarity: String,
    pub similar_autoplay: bool,
    pub sound_genres_shown: bool,

    /// Look for a new version when the app is opened. It is never fetched or installed unasked.
    pub auto_update: bool,

    #[serde(flatten)]
    pub other: Map<String, Value>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            tab: "albums".to_string(),
            onboarding_complete: false,
            theme: ThemeChoice::default(),
            dynamic_theme: false,
            language: LangChoice::default(),
            font_scale: FontScale::default(),
            app_font: "system".to_string(),
            blur_background: BlurBackground::default(),
            blur_intensity: BLUR_INTENSITY_DEFAULT,
            blur_interface_opacity: BLUR_INTERFACE_OPACITY_DEFAULT,
            show_repeat_shuffle: true,
            show_time_labels: true,
            show_track_duration: true,
            now_playing_details: NowPlayingDetails::default(),
            cover_show_artist: true,
            cover_show_progress: true,
            cover_show_controls: true,
            cover_art_3d_enabled: false,
            cover_art_3d_style: CoverArt3DStyle::default(),
            full_screen_mode: FullScreenMode::default(),
            // On, as in the first version of this app.
            spectrum_visible: true,
            spectrum_style: SpectrumStyle::default(),
            spectrum_color: SpectrumColor::default(),
            spectrum_gain: SpectrumGain::default(),
            spectrum_tilt: SpectrumTilt::default(),
            spectrum_smoothing: SpectrumSmoothing::default(),
            spectrum_frame_rate: SpectrumFrameRate::default(),
            // Off, unlike the desktop: it draws behind every page and a phone runs on a battery.
            spectrum_backdrop: false,
            spectrum_backdrop_blur: SPECTRUM_BACKDROP_BLUR_DEFAULT,
            spectrum_backdrop_opacity: SPECTRUM_BACKDROP_OPACITY_DEFAULT,
            music_folders: Vec::new(),
            liked_enabled: true,
            playlists_enabled: true,
            genres_enabled: true,
            tools_enabled: true,
            folder_playlists: false,
            collapsed_playlist_groups: Vec::new(),
            albums_layout: LibraryLayout::Grid,
            albums_sort: AlbumsSort::default(),
            albums_sort_desc: false,
            albums_grouped: false,
            albums_show_year: true,
            albums_show_genre: true,
            albums_show_artist: true,
            artists_layout: LibraryLayout::List,
            artists_grouping: ArtistGrouping::default(),
            artists_sort: ArtistsSort::default(),
            artists_sort_desc: false,
            artists_grouped: false,
            all_tracks_sort: AllTracksSort::Title,
            all_tracks_sort_desc: false,
            genres_sort: GenreSort::default(),
            genres_sort_desc: false,
            playlists_show_artist: true,
            playlists_show_album: false,
            playlists_show_year: false,
            playlists_show_unavailable: true,
            volume_normalization: false,
            equalizer: EqualizerSettings::default(),
            crossfade: CrossfadeSettings::default(),
            sleep_timer: SleepTimerSettings::default(),
            queue_deduplication: false,
            lyrics_font_size: LYRICS_FONT_SIZE_DEFAULT,
            lyrics_karaoke_fill: true,
            lyrics_dim_inactive: true,
            lyrics_blur: false,
            lyrics_wave: true,
            lyrics_bold: true,
            lyrics_italic: false,
            lyrics_from_internet: true,
            lyrics_prefer_web: false,
            artist_info_from_internet: true,
            network_cache_gb: NETWORK_CACHE_GB_DEFAULT,
            playlist_sync: PlaylistSyncSettings::default(),
            torrents_enabled: false,
            torrent_upload: TorrentUpload::default(),
            torrents_metered: false,
            cast_enabled: true,
            cast_device_volume: true,
            exact_usb: false,
            remote_enabled: false,
            remote_port: pawse_remote::DEFAULT_PORT,
            similar_tracks_enabled: false,
            similar_familiarity: "any".to_string(),
            similar_autoplay: true,
            sound_genres_shown: false,
            auto_update: true,
            other: Map::new(),
        }
    }
}

fn within(value: f32, low: f32, high: f32, otherwise: f32) -> f32 {
    if value.is_finite() {
        value.clamp(low, high)
    } else {
        otherwise
    }
}

impl Preferences {
    /// One unreadable value costs that value, not all the others.
    fn read(stored: Map<String, Value>) -> Self {
        if let Ok(all) = serde_json::from_value(Value::Object(stored.clone())) {
            return Self::sanitized(all);
        }
        let mut settings = Self::default();
        for (key, value) in stored {
            if let Err(error) = settings.set(&key, value) {
                log::warn!("setting {key} is unreadable: {error}");
            }
        }
        settings
    }

    fn to_map(&self) -> Map<String, Value> {
        match serde_json::to_value(self) {
            Ok(Value::Object(map)) => map,
            _ => Map::new(),
        }
    }

    pub fn set(&mut self, key: &str, value: Value) -> Result<(), String> {
        let mut map = self.to_map();
        map.insert(key.to_string(), value);
        let all: Self = serde_json::from_value(Value::Object(map)).map_err(|e| e.to_string())?;
        *self = all.sanitized();
        Ok(())
    }

    fn sanitized(mut self) -> Self {
        let range = |value: &mut f32, low, high, otherwise| {
            *value = within(*value, low, high, otherwise);
        };
        range(
            &mut self.lyrics_font_size,
            LYRICS_FONT_SIZE_MIN,
            LYRICS_FONT_SIZE_MAX,
            LYRICS_FONT_SIZE_DEFAULT,
        );
        range(
            &mut self.blur_intensity,
            BLUR_INTENSITY_MIN,
            BLUR_INTENSITY_MAX,
            BLUR_INTENSITY_DEFAULT,
        );
        range(
            &mut self.blur_interface_opacity,
            BLUR_INTERFACE_OPACITY_MIN,
            BLUR_INTERFACE_OPACITY_MAX,
            BLUR_INTERFACE_OPACITY_DEFAULT,
        );
        range(
            &mut self.spectrum_backdrop_blur,
            SPECTRUM_BACKDROP_BLUR_MIN,
            SPECTRUM_BACKDROP_BLUR_MAX,
            SPECTRUM_BACKDROP_BLUR_DEFAULT,
        );
        range(
            &mut self.spectrum_backdrop_opacity,
            SPECTRUM_BACKDROP_OPACITY_MIN,
            SPECTRUM_BACKDROP_OPACITY_MAX,
            SPECTRUM_BACKDROP_OPACITY_DEFAULT,
        );
        self.crossfade = self.crossfade.sanitized();
        self.sleep_timer = self.sleep_timer.sanitized();
        self.equalizer.bands.truncate(equalizer::MAX_BANDS);
        for band in &mut self.equalizer.bands {
            *band = band.clamped();
        }
        self
    }

    pub fn network_cache_bytes(&self) -> u64 {
        u64::from(self.network_cache_gb.max(1)) << 30
    }

    pub fn spectrum(&self) -> EffectiveSpectrumSettings {
        EffectiveSpectrumSettings {
            visible: self.spectrum_visible,
            style: self.spectrum_style,
            color: self.spectrum_color,
            gain: self.spectrum_gain,
            tilt: self.spectrum_tilt,
            smoothing: self.spectrum_smoothing,
            frame_rate: self.spectrum_frame_rate,
            backdrop: self.spectrum_backdrop,
            backdrop_blur: self.spectrum_backdrop_blur,
            backdrop_opacity: self.spectrum_backdrop_opacity,
            track_spectrum_preview: true,
        }
    }

    /// What the first version kept in Android's shared preferences.
    fn migrated(old: &Map<String, Value>) -> Self {
        let number = |key: &str| old.get(key).and_then(Value::as_i64).unwrap_or(0);
        let on = |key: &str, otherwise| old.get(key).and_then(Value::as_bool).unwrap_or(otherwise);
        let mut settings = Self {
            tab: ["albums", "artists", "tracks", "playlists"]
                .get(number("tab") as usize)
                .unwrap_or(&"albums")
                .to_string(),
            theme: match number("theme") {
                1 => ThemeChoice::Named(LIGHT.to_string()),
                2 => ThemeChoice::Named(DARK.to_string()),
                _ => ThemeChoice::System,
            },
            dynamic_theme: on("adaptive", false),
            spectrum_visible: on("spectrum", true),
            volume_normalization: on("normalize", false),
            all_tracks_sort: match number("sort") {
                1 => AllTracksSort::Artist,
                2 => AllTracksSort::Album,
                3 => AllTracksSort::DateAdded,
                _ => AllTracksSort::Title,
            },
            all_tracks_sort_desc: number("sort") == 3,
            // Somebody who had the app needs no welcome.
            onboarding_complete: !old.is_empty(),
            ..Self::default()
        };
        let gains = old.get("gains").and_then(Value::as_str).unwrap_or_default();
        settings.equalizer.enabled = on("equalizer", false);
        settings.equalizer.bands = gains
            .split(',')
            .filter_map(|gain| gain.parse::<f64>().ok())
            .take(10)
            .enumerate()
            .map(|(octave, tenths)| {
                let hz = OLD_LOWEST_BAND_HZ * f64::from(1u32 << octave);
                Band::new(Kind::Peak, hz, tenths / 10., std::f64::consts::SQRT_2)
            })
            .filter(|band| !band.is_flat())
            .collect();
        settings.sanitized()
    }
}

/// The plain themes by name, as `gpui-component` calls them.
pub const LIGHT: &str = "Default Light";
pub const DARK: &str = "Default Dark";
const OLD_LOWEST_BAND_HZ: f64 = 31.25;

pub struct Store {
    file: PathBuf,
    current: Mutex<Preferences>,
}

impl Store {
    /// `old` is what the first version had saved, looked at only when there is no file yet.
    pub fn open(directory: &Path, old: &str) -> Self {
        let file = directory.join("settings.json");
        let stored = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok());
        let current = match stored {
            Some(stored) => Preferences::read(stored),
            None => Preferences::migrated(&serde_json::from_str(old).unwrap_or_default()),
        };
        Self {
            file,
            current: Mutex::new(current),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Preferences> {
        self.current.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn get(&self) -> Preferences {
        self.lock().clone()
    }

    pub fn with<T>(&self, read: impl FnOnce(&Preferences) -> T) -> T {
        read(&self.lock())
    }

    /// Everything as one JSON object, for the views.
    pub fn snapshot(&self) -> String {
        Value::Object(self.lock().to_map()).to_string()
    }

    /// Change one value, and get it back the way it was understood.
    pub fn set(&self, key: &str, value: Value) -> Option<Value> {
        let mut settings = self.lock();
        if let Err(error) = settings.set(key, value) {
            log::warn!("cannot set {key}: {error}");
        }
        settings.to_map().remove(key)
    }

    /// Write the file. Not done by `set`, which runs on the main thread.
    pub fn save(&self) {
        let text = self.snapshot();
        let fresh = self.file.with_extension("new");
        let written =
            std::fs::write(&fresh, text).and_then(|()| std::fs::rename(&fresh, &self.file));
        if let Err(error) = written {
            log::error!("cannot save the settings: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream::tests::scratch_dir;
    use serde_json::json;

    fn fresh(name: &str) -> PathBuf {
        let dir = scratch_dir(name);
        let _ = std::fs::remove_file(dir.join("settings.json"));
        dir
    }

    #[test]
    fn what_was_set_is_there_after_a_restart_with_what_is_unknown() {
        let dir = fresh("prefs");
        std::fs::write(
            dir.join("settings.json"),
            r#"{"theme":"Ayu Dark","jellyfin_servers":[{"url":"http://nas"}],"lyrics_font_size":"huge"}"#,
        )
        .unwrap();
        let store = Store::open(&dir, "{}");
        assert_eq!(store.with(|p| p.theme.as_key()), "Ayu Dark");
        assert_eq!(store.with(|p| p.lyrics_font_size), LYRICS_FONT_SIZE_DEFAULT);
        assert_eq!(store.set("lyrics_font_size", json!(500)), Some(json!(32.0)));
        assert_eq!(
            store.set("albums_layout", json!("sideways")),
            Some(json!("grid"))
        );
        store.set("albums_layout", json!("list"));
        store.save();

        let again = Store::open(&dir, "{}").get();
        assert_eq!(again.albums_layout, LibraryLayout::List);
        assert_eq!(again.other["jellyfin_servers"][0]["url"], "http://nas");
    }

    #[test]
    fn the_first_versions_settings_come_along_once() {
        let dir = fresh("prefs-old");
        let old = r#"{"tab":3,"theme":2,"adaptive":true,"spectrum":false,"normalize":true,
            "sort":3,"equalizer":true,"gains":"0,35,0,0,0,0,0,0,0,-120,"}"#;
        let store = Store::open(&dir, old);
        let settings = store.get();
        assert_eq!(settings.tab, "playlists");
        assert_eq!(settings.theme, ThemeChoice::Named(DARK.into()));
        assert!(settings.dynamic_theme && settings.volume_normalization);
        assert!(!settings.spectrum_visible && settings.onboarding_complete);
        assert_eq!(settings.all_tracks_sort, AllTracksSort::DateAdded);
        let bands = &settings.equalizer.bands;
        assert_eq!(bands.len(), 2);
        assert_eq!((bands[0].freq, bands[0].gain), (62.5, 3.5));
        assert_eq!((bands[1].freq, bands[1].gain), (16_000., -12.));
        store.save();
        assert_eq!(Store::open(&dir, r#"{"tab":1}"#).get().tab, "playlists");
    }

    #[test]
    fn a_new_install_is_welcomed() {
        let store = Store::open(&fresh("prefs-new"), "{}");
        assert_eq!(store.get(), Preferences::default());
        assert!(!store.get().onboarding_complete);
    }
}
