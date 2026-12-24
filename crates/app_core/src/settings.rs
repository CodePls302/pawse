//! The value types of the settings both apps have, with their stored names and ranges. The
//! desktop's `UserSettings` and the phone's `Preferences` are made of them.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Default)]
pub enum ThemeChoice {
    #[default]
    System,
    Named(String),
}

impl ThemeChoice {
    pub fn as_key(&self) -> String {
        match self {
            ThemeChoice::System => "system".to_string(),
            ThemeChoice::Named(name) => name.clone(),
        }
    }

    pub fn from_key(s: &str) -> Self {
        if s == "system" {
            Self::System
        } else {
            Self::Named(s.to_string())
        }
    }
}

impl From<ThemeChoice> for String {
    fn from(c: ThemeChoice) -> Self {
        c.as_key()
    }
}

impl From<String> for ThemeChoice {
    fn from(s: String) -> Self {
        ThemeChoice::from_key(&s)
    }
}

impl Serialize for ThemeChoice {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.as_key())
    }
}

impl<'de> Deserialize<'de> for ThemeChoice {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Ok(ThemeChoice::from_key(&s))
    }
}

/// UI language. `System` follows the OS locale; `Named` pins a specific
/// language by its short code (e.g. "ru"). Serialized as a plain string,
/// mirroring [`ThemeChoice`].
#[derive(Debug, Clone, PartialEq, Default)]
pub enum LangChoice {
    #[default]
    System,
    Named(String),
}

impl LangChoice {
    pub fn as_key(&self) -> String {
        match self {
            LangChoice::System => "system".to_string(),
            LangChoice::Named(code) => code.clone(),
        }
    }

    pub fn from_key(s: &str) -> Self {
        if s == "system" {
            Self::System
        } else {
            Self::Named(s.to_string())
        }
    }
}

impl From<LangChoice> for String {
    fn from(c: LangChoice) -> Self {
        c.as_key()
    }
}

impl From<String> for LangChoice {
    fn from(s: String) -> Self {
        LangChoice::from_key(&s)
    }
}

impl Serialize for LangChoice {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.as_key())
    }
}

impl<'de> Deserialize<'de> for LangChoice {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Ok(LangChoice::from_key(&s))
    }
}

pub const LYRICS_FONT_SIZE_MIN: f32 = 12.;

pub const LYRICS_FONT_SIZE_MAX: f32 = 32.;

pub const LYRICS_FONT_SIZE_DEFAULT: f32 = 16.;

pub const BLUR_INTENSITY_MIN: f32 = 0.;

pub const BLUR_INTENSITY_MAX: f32 = 20.;

pub const BLUR_INTENSITY_DEFAULT: f32 = 10.;

pub const BLUR_INTERFACE_OPACITY_MIN: f32 = 0.;

pub const BLUR_INTERFACE_OPACITY_MAX: f32 = 200.;

pub const BLUR_INTERFACE_OPACITY_DEFAULT: f32 = 100.;

pub const SPECTRUM_BACKDROP_BLUR_MIN: f32 = 12.;

pub const SPECTRUM_BACKDROP_BLUR_MAX: f32 = 96.;

pub const SPECTRUM_BACKDROP_BLUR_DEFAULT: f32 = 36.;

pub const SPECTRUM_BACKDROP_OPACITY_MIN: f32 = 10.;

pub const SPECTRUM_BACKDROP_OPACITY_MAX: f32 = 100.;

pub const SPECTRUM_BACKDROP_OPACITY_DEFAULT: f32 = 50.;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RepeatModePersist {
    #[default]
    Off,
    All,
    One,
    StopAfterTrack,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FontScale {
    #[default]
    Small,
    Medium,
    Large,
}

impl FontScale {
    /// The root text size, in pixels.
    pub fn px(self) -> f32 {
        match self {
            FontScale::Small => 16.,
            FontScale::Medium => 19.,
            FontScale::Large => 22.,
        }
    }

    pub fn ui_scale(self) -> f32 {
        match self {
            FontScale::Small => 1.0,
            FontScale::Medium => 1.1,
            FontScale::Large => 1.2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BlurBackground {
    Off,
    #[default]
    CoverView,
    AllViews,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FullScreenMode {
    System,
    #[default]
    Windowed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AlbumsArtistDisplay {
    #[default]
    Inline,
    Column,
    Hidden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CoverArt3DStyle {
    #[default]
    CdJewelCase,
    Vinyl,
    FloppyDisk,
    Cube,
    Cassette,
}

impl CoverArt3DStyle {
    pub const ALL: [CoverArt3DStyle; 5] = [
        CoverArt3DStyle::CdJewelCase,
        CoverArt3DStyle::Vinyl,
        CoverArt3DStyle::FloppyDisk,
        CoverArt3DStyle::Cube,
        CoverArt3DStyle::Cassette,
    ];

    pub fn label(self) -> &'static str {
        match self {
            CoverArt3DStyle::CdJewelCase => "CD Case",
            CoverArt3DStyle::Vinyl => "Vinyl",
            CoverArt3DStyle::FloppyDisk => "Floppy Disk",
            CoverArt3DStyle::Cube => "3D Cube",
            CoverArt3DStyle::Cassette => "Cassette",
        }
    }

    pub fn next(self) -> Self {
        match self {
            CoverArt3DStyle::CdJewelCase => CoverArt3DStyle::Vinyl,
            CoverArt3DStyle::Vinyl => CoverArt3DStyle::FloppyDisk,
            CoverArt3DStyle::FloppyDisk => CoverArt3DStyle::Cube,
            CoverArt3DStyle::Cube => CoverArt3DStyle::Cassette,
            CoverArt3DStyle::Cassette => CoverArt3DStyle::CdJewelCase,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SpectrumStyle {
    Cover,
    #[default]
    Silhouette,
    Zones,
    Analyzer,
    Monstercat,
    SoundCloud,
    Gutter,
    Braindance,
    #[serde(rename = "wavetrain_3d")]
    Wavetrain3D,
    #[serde(rename = "wavetrain_ribbon_3d")]
    WavetrainRibbon3D,
    #[serde(rename = "wavetrain_mesh_3d")]
    WavetrainMesh3D,
}

impl SpectrumStyle {
    pub fn is_wavetrain(self) -> bool {
        matches!(
            self,
            Self::Wavetrain3D | Self::WavetrainRibbon3D | Self::WavetrainMesh3D
        )
    }
}

/// Colour of the spectrum; `Theme` follows the theme accent (SoundCloud keeps
/// its orange then).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SpectrumColor {
    #[default]
    Theme,
    White,
    Cyan,
    Pink,
    Purple,
    Red,
    Orange,
    Lime,
    Rainbow,
}

impl SpectrumColor {
    pub const ALL: [SpectrumColor; 9] = [
        SpectrumColor::Theme,
        SpectrumColor::White,
        SpectrumColor::Cyan,
        SpectrumColor::Pink,
        SpectrumColor::Purple,
        SpectrumColor::Red,
        SpectrumColor::Orange,
        SpectrumColor::Lime,
        SpectrumColor::Rainbow,
    ];

    /// A fixed colour, or `None` for Theme and Rainbow.
    pub fn rgb(self) -> Option<u32> {
        match self {
            SpectrumColor::Theme | SpectrumColor::Rainbow => None,
            SpectrumColor::White => Some(0xf2f2f5),
            SpectrumColor::Cyan => Some(0x22d3ee),
            SpectrumColor::Pink => Some(0xff2bd6),
            SpectrumColor::Purple => Some(0xa855f7),
            SpectrumColor::Red => Some(0xff3b47),
            SpectrumColor::Orange => Some(0xff7a1a),
            SpectrumColor::Lime => Some(0xa3e635),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            SpectrumColor::Theme => "Theme",
            SpectrumColor::White => "White",
            SpectrumColor::Cyan => "Cyan",
            SpectrumColor::Pink => "Pink",
            SpectrumColor::Purple => "Purple",
            SpectrumColor::Red => "Red",
            SpectrumColor::Orange => "Orange",
            SpectrumColor::Lime => "Lime",
            SpectrumColor::Rainbow => "Rainbow",
        }
    }
}

/// Typeface for the whole UI. `System` keeps whatever the theme uses; the
/// rest name font families installed on the system (fontconfig).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AppFont {
    #[default]
    System,
    Hermes,
    HermesDisplay,
    Spotify,
    JetBrainsMono,
    FiraCode,
    ShareTechMono,
    Vt323,
    Orbitron,
    SpaceMono,
    IbmPlexMono,
    Rajdhani,
    MajorMono,
}

impl AppFont {
    pub const ALL: [AppFont; 13] = [
        AppFont::System,
        AppFont::Hermes,
        AppFont::HermesDisplay,
        AppFont::Spotify,
        AppFont::JetBrainsMono,
        AppFont::FiraCode,
        AppFont::ShareTechMono,
        AppFont::Vt323,
        AppFont::Orbitron,
        AppFont::SpaceMono,
        AppFont::IbmPlexMono,
        AppFont::Rajdhani,
        AppFont::MajorMono,
    ];

    /// Font family name, or `None` to leave the theme's font alone.
    pub fn family(self) -> Option<&'static str> {
        match self {
            AppFont::System => None,
            AppFont::Hermes => Some("Collapse"),
            AppFont::HermesDisplay => Some("Mondwest"),
            AppFont::Spotify => Some("Figtree"),
            AppFont::JetBrainsMono => Some("JetBrains Mono"),
            AppFont::FiraCode => Some("FiraCode Nerd Font"),
            AppFont::ShareTechMono => Some("Share Tech Mono"),
            AppFont::Vt323 => Some("VT323"),
            AppFont::Orbitron => Some("Orbitron"),
            AppFont::SpaceMono => Some("Space Mono"),
            AppFont::IbmPlexMono => Some("IBM Plex Mono"),
            AppFont::Rajdhani => Some("Rajdhani"),
            AppFont::MajorMono => Some("Major Mono Display"),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            AppFont::System => "System",
            AppFont::Hermes => "Hermes",
            AppFont::HermesDisplay => "Hermes Display",
            AppFont::Spotify => "Spotify",
            AppFont::JetBrainsMono => "JetBrains Mono",
            AppFont::FiraCode => "Fira Code",
            AppFont::ShareTechMono => "Share Tech Mono",
            AppFont::Vt323 => "VT323",
            AppFont::Orbitron => "Orbitron",
            AppFont::SpaceMono => "Space Mono",
            AppFont::IbmPlexMono => "IBM Plex Mono",
            AppFont::Rajdhani => "Rajdhani",
            AppFont::MajorMono => "Major Mono",
        }
    }
}

/// How tall the spectrum reaches for the same level: moves the top of the
/// dB scale down (High) or up (Low).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SpectrumGain {
    Low,
    #[default]
    Normal,
    High,
}

impl SpectrumGain {
    pub const ALL: [SpectrumGain; 3] =
        [SpectrumGain::Low, SpectrumGain::Normal, SpectrumGain::High];

    pub fn db(self) -> f32 {
        match self {
            SpectrumGain::Low => -6.,
            SpectrumGain::Normal => 0.,
            SpectrumGain::High => 8.,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            SpectrumGain::Low => "Low",
            SpectrumGain::Normal => "Normal",
            SpectrumGain::High => "High",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SpectrumTilt {
    Off,
    Gentle,
    #[default]
    Standard,
}

impl SpectrumTilt {
    pub fn db_per_octave(self) -> f32 {
        match self {
            SpectrumTilt::Off => 0.0,
            SpectrumTilt::Gentle => 3.0,
            SpectrumTilt::Standard => 4.5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SpectrumFrameRate {
    HighRefresh,
    #[default]
    Smooth,
    Efficient,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SpectrumSmoothing {
    #[default]
    Auto,
    Third,
    Sixth,
    Twelfth,
}

impl SpectrumSmoothing {
    pub fn octaves(self, style: SpectrumStyle) -> f32 {
        match self {
            SpectrumSmoothing::Auto => match style {
                SpectrumStyle::Cover | SpectrumStyle::Silhouette => 1.0 / 3.0,
                SpectrumStyle::Zones | SpectrumStyle::Analyzer => 1.0 / 6.0,
                SpectrumStyle::Monstercat
                | SpectrumStyle::Gutter
                | SpectrumStyle::Braindance
                | SpectrumStyle::Wavetrain3D
                | SpectrumStyle::WavetrainRibbon3D
                | SpectrumStyle::WavetrainMesh3D => 1.0 / 6.0,
                SpectrumStyle::SoundCloud => 1.0 / 12.0,
            },
            SpectrumSmoothing::Third => 1.0 / 3.0,
            SpectrumSmoothing::Sixth => 1.0 / 6.0,
            SpectrumSmoothing::Twelfth => 1.0 / 12.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NowPlayingDetails {
    #[default]
    Specs,
    Year,
    Album,
    Hidden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LibraryLayout {
    List,
    #[default]
    Grid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AlbumsSort {
    #[default]
    Artist,
    Title,
    Year,
}

impl AlbumsSort {
    pub const ALL: [AlbumsSort; 3] = [AlbumsSort::Artist, AlbumsSort::Title, AlbumsSort::Year];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ArtistsSort {
    #[default]
    Name,
    Tracks,
}

impl ArtistsSort {
    pub const ALL: [ArtistsSort; 2] = [ArtistsSort::Name, ArtistsSort::Tracks];

    pub fn default_desc(self) -> bool {
        self == ArtistsSort::Tracks
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ArtistPicture {
    Photo,
    #[default]
    Covers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum QueueSourcePersist {
    #[default]
    Unknown,
    Playlist(i64),
    AllTracks,
}

pub const CROSSFADE_MAX_SECS: f32 = 12.;

pub const CROSSFADE_STEP_SECS: f32 = 0.5;

/// Crossfade between tracks (`crossfade.rs`). `secs` 0 is off, the default, so
/// the hand-over stays gapless until the user opts in.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CrossfadeSettings {
    pub secs: f32,
    pub keep_albums_gapless: bool,
}

impl Default for CrossfadeSettings {
    fn default() -> Self {
        Self {
            secs: 0.,
            keep_albums_gapless: true,
        }
    }
}

impl CrossfadeSettings {
    /// On a slider step inside the range; anything unreadable is off.
    pub fn sanitized(mut self) -> Self {
        self.secs = if self.secs.is_finite() {
            let steps = (self.secs / CROSSFADE_STEP_SECS).round();
            (steps * CROSSFADE_STEP_SECS).clamp(0., CROSSFADE_MAX_SECS)
        } else {
            0.
        };
        self
    }

    pub fn fade(&self) -> std::time::Duration {
        std::time::Duration::from_secs_f32(self.secs.max(0.))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EqualizerSettings {
    pub enabled: bool,
    pub bands: Vec<equalizer::Band>,
    pub source: Option<String>,
    pub profile: Option<String>,
}

impl EqualizerSettings {
    pub fn active_bands(&self) -> Option<Vec<equalizer::Band>> {
        self.enabled.then(|| self.bands.clone())
    }
}

pub const SLEEP_TIMER_DURATIONS: [u32; 6] = [15, 30, 45, 60, 90, 120];

pub const SLEEP_TIMER_MAX_MIN: u32 = 12 * 60;

pub const SLEEP_TIMER_FADE_STEPS: [u32; 26] = [
    5, 10, 15, 20, 25, 30, 40, 50, 60, 75, 90, 120, 180, 240, 300, 360, 480, 600, 720, 900, 1200,
    1500, 1800, 2400, 3000, 3600,
];

pub fn sleep_timer_fade_step(secs: u32) -> usize {
    SLEEP_TIMER_FADE_STEPS
        .iter()
        .enumerate()
        .min_by_key(|(_, step)| step.abs_diff(secs))
        .map_or(0, |(ix, _)| ix)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SleepTimerSettings {
    pub fade_out: bool,
    pub fade_secs: u32,
    pub auto: bool,
    pub auto_from_min: u16,
    pub auto_until_min: u16,
    pub auto_duration_min: u32,
}

impl Default for SleepTimerSettings {
    fn default() -> Self {
        Self {
            fade_out: true,
            fade_secs: 30,
            auto: false,
            auto_from_min: 23 * 60,
            auto_until_min: 6 * 60,
            auto_duration_min: 30,
        }
    }
}

impl SleepTimerSettings {
    pub fn sanitized(mut self) -> Self {
        let default = Self::default();
        if self.auto_from_min >= 24 * 60 {
            self.auto_from_min = default.auto_from_min;
        }
        if self.auto_until_min >= 24 * 60 {
            self.auto_until_min = default.auto_until_min;
        }
        if self.auto_duration_min == 0 {
            self.auto_duration_min = default.auto_duration_min;
        }
        self.auto_duration_min = self.auto_duration_min.min(SLEEP_TIMER_MAX_MIN);
        self.fade_secs = SLEEP_TIMER_FADE_STEPS[sleep_timer_fade_step(self.fade_secs)];
        self
    }
}
