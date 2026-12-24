//! A theme and spectrum settings that belong to a playlist: stored with it, and in force
//! only while it plays.

use i18n::{SharedString, spectrum_strings};
use serde::{Deserialize, Serialize};

use crate::queue::QueueSource;
use crate::settings::{
    SPECTRUM_BACKDROP_BLUR_MAX, SPECTRUM_BACKDROP_BLUR_MIN, SPECTRUM_BACKDROP_OPACITY_MAX,
    SPECTRUM_BACKDROP_OPACITY_MIN, SpectrumColor, SpectrumFrameRate, SpectrumGain,
    SpectrumSmoothing, SpectrumStyle, SpectrumTilt, ThemeChoice,
};

/// Optional per-playlist overrides for Pawse's spectrum settings.
/// Every `None` field falls back to the user's normal `SettingsStore` value.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PlaylistSpectrumOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<SpectrumStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<SpectrumColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gain: Option<SpectrumGain>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tilt: Option<SpectrumTilt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smoothing: Option<SpectrumSmoothing>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_rate: Option<SpectrumFrameRate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backdrop: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backdrop_blur: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backdrop_opacity: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_spectrum_preview: Option<bool>,
}

impl PlaylistSpectrumOverride {
    pub fn is_empty(&self) -> bool {
        self.visible.is_none()
            && self.style.is_none()
            && self.color.is_none()
            && self.gain.is_none()
            && self.tilt.is_none()
            && self.smoothing.is_none()
            && self.frame_rate.is_none()
            && self.backdrop.is_none()
            && self.backdrop_blur.is_none()
            && self.backdrop_opacity.is_none()
            && self.track_spectrum_preview.is_none()
    }

    pub fn parse_json(raw: Option<&str>) -> Self {
        raw.and_then(|s| serde_json::from_str::<Self>(s).ok())
            .unwrap_or_default()
    }

    pub fn to_json_opt(&self) -> Option<String> {
        if self.is_empty() {
            None
        } else {
            serde_json::to_string(self).ok()
        }
    }

    pub fn summary_parts(&self) -> Vec<String> {
        let mut parts = Vec::new();
        if let Some(style) = self.style {
            parts.push(style_label(style).to_string());
        }
        if let Some(color) = self.color {
            parts.push(color.name().to_string());
        }
        if let Some(backdrop) = self.backdrop {
            parts.push(if backdrop {
                "Backdrop on".into()
            } else {
                "Backdrop off".into()
            });
        }
        if let Some(visible) = self.visible {
            parts.push(if visible {
                "Spectrum on".into()
            } else {
                "Spectrum off".into()
            });
        }
        if let Some(dock) = self.track_spectrum_preview {
            parts.push(if dock {
                "Dock on".into()
            } else {
                "Dock off".into()
            });
        }
        if parts.is_empty() && !self.is_empty() {
            parts.push("Custom spectrum".into());
        }
        parts
    }
}

/// Concise human-readable summary of a playlist's configured overrides (for badges/tooltips).
pub fn describe_overrides(
    theme_override: Option<&str>,
    spectrum_override: Option<&str>,
) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(key) = theme_override.filter(|s| !s.trim().is_empty()) {
        let choice = ThemeChoice::from_key(key);
        let label = match choice {
            ThemeChoice::System => "System".to_string(),
            ThemeChoice::Named(name) => name,
        };
        parts.push(format!("Theme: {label}"));
    }
    let spec = PlaylistSpectrumOverride::parse_json(spectrum_override);
    if !spec.is_empty() {
        let spec_parts = spec.summary_parts();
        if !spec_parts.is_empty() {
            parts.push(format!("Spectrum: {}", spec_parts.join(", ")));
        }
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// Resolved effective spectrum settings combining user defaults and any active playlist override.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EffectiveSpectrumSettings {
    pub visible: bool,
    pub style: SpectrumStyle,
    pub color: SpectrumColor,
    pub gain: SpectrumGain,
    pub tilt: SpectrumTilt,
    pub smoothing: SpectrumSmoothing,
    pub frame_rate: SpectrumFrameRate,
    pub backdrop: bool,
    pub backdrop_blur: f32,
    pub backdrop_opacity: f32,
    pub track_spectrum_preview: bool,
}

pub fn resolve_spectrum(
    base: EffectiveSpectrumSettings,
    override_cfg: Option<&PlaylistSpectrumOverride>,
) -> EffectiveSpectrumSettings {
    let Some(ov) = override_cfg else {
        return base;
    };
    let blur = ov
        .backdrop_blur
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(SPECTRUM_BACKDROP_BLUR_MIN, SPECTRUM_BACKDROP_BLUR_MAX))
        .unwrap_or(base.backdrop_blur);
    let opacity = ov
        .backdrop_opacity
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(SPECTRUM_BACKDROP_OPACITY_MIN, SPECTRUM_BACKDROP_OPACITY_MAX))
        .unwrap_or(base.backdrop_opacity);
    EffectiveSpectrumSettings {
        visible: ov.visible.unwrap_or(base.visible),
        style: ov.style.unwrap_or(base.style),
        color: ov.color.unwrap_or(base.color),
        gain: ov.gain.unwrap_or(base.gain),
        tilt: ov.tilt.unwrap_or(base.tilt),
        smoothing: ov.smoothing.unwrap_or(base.smoothing),
        frame_rate: ov.frame_rate.unwrap_or(base.frame_rate),
        backdrop: ov.backdrop.unwrap_or(base.backdrop),
        backdrop_blur: blur,
        backdrop_opacity: opacity,
        track_spectrum_preview: ov
            .track_spectrum_preview
            .unwrap_or(base.track_spectrum_preview),
    }
}

pub fn resolve_theme(
    user_theme: &ThemeChoice,
    playlist_theme_override: Option<&ThemeChoice>,
) -> ThemeChoice {
    playlist_theme_override
        .cloned()
        .unwrap_or_else(|| user_theme.clone())
}

/// Pure rule deciding which playlist (if any) currently drives appearance overrides.
pub fn resolve_active_playlist_id(
    source: QueueSource,
    has_current_track: bool,
    playback_active: bool,
) -> Option<i64> {
    match source {
        QueueSource::Playlist(id) if has_current_track && playback_active => Some(id),
        _ => None,
    }
}

pub fn style_label(style: SpectrumStyle) -> SharedString {
    let s = spectrum_strings();
    match style {
        SpectrumStyle::Cover => s.style_cover.clone(),
        SpectrumStyle::Silhouette => s.style_silhouette.clone(),
        SpectrumStyle::Zones => s.style_zones.clone(),
        SpectrumStyle::Analyzer => s.style_analyzer.clone(),
        // brand-inspired looks: names are the same in every language
        SpectrumStyle::Monstercat => SharedString::new_static("Monstercat"),
        SpectrumStyle::SoundCloud => SharedString::new_static("SoundCloud"),
        SpectrumStyle::Gutter => SharedString::new_static("Dubstep Gutter"),
        SpectrumStyle::Braindance => SharedString::new_static("Braindance"),
        SpectrumStyle::Wavetrain3D => SharedString::new_static("3D Wavetrain"),
        SpectrumStyle::WavetrainRibbon3D => SharedString::new_static("3D Ribbon"),
        SpectrumStyle::WavetrainMesh3D => SharedString::new_static("3D Mesh"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_base() -> EffectiveSpectrumSettings {
        EffectiveSpectrumSettings {
            visible: true,
            style: SpectrumStyle::Silhouette,
            color: SpectrumColor::Theme,
            gain: SpectrumGain::Normal,
            tilt: SpectrumTilt::Standard,
            smoothing: SpectrumSmoothing::Auto,
            frame_rate: SpectrumFrameRate::Smooth,
            backdrop: true,
            backdrop_blur: 36.,
            backdrop_opacity: 50.,
            track_spectrum_preview: true,
        }
    }

    #[test]
    fn spectrum_override_serialization_round_trip_and_empty_normalization() {
        let empty = PlaylistSpectrumOverride::default();
        assert!(empty.is_empty());
        assert_eq!(empty.to_json_opt(), None);

        let ov = PlaylistSpectrumOverride {
            visible: Some(true),
            style: Some(SpectrumStyle::Monstercat),
            color: Some(SpectrumColor::Cyan),
            gain: Some(SpectrumGain::High),
            tilt: Some(SpectrumTilt::Gentle),
            smoothing: Some(SpectrumSmoothing::Sixth),
            frame_rate: Some(SpectrumFrameRate::HighRefresh),
            backdrop: Some(false),
            backdrop_blur: Some(48.),
            backdrop_opacity: Some(75.),
            track_spectrum_preview: Some(false),
        };
        assert!(!ov.is_empty());
        let json = ov.to_json_opt().expect("non-empty JSON");
        let parsed = PlaylistSpectrumOverride::parse_json(Some(&json));
        assert_eq!(parsed, ov);
        assert_eq!(
            PlaylistSpectrumOverride::parse_json(Some("{invalid")),
            empty
        );
        assert_eq!(PlaylistSpectrumOverride::parse_json(None), empty);
    }

    #[test]
    fn effective_spectrum_merges_overrides_and_restores_defaults_when_cleared() {
        let base = sample_base();
        let ov = PlaylistSpectrumOverride {
            style: Some(SpectrumStyle::SoundCloud),
            color: Some(SpectrumColor::Orange),
            backdrop: Some(false),
            backdrop_blur: Some(999.),
            backdrop_opacity: Some(-10.),
            track_spectrum_preview: Some(false),
            ..Default::default()
        };

        let active = resolve_spectrum(base, Some(&ov));
        assert_eq!(active.style, SpectrumStyle::SoundCloud);
        assert_eq!(active.color, SpectrumColor::Orange);
        assert!(!active.backdrop);
        assert_eq!(active.backdrop_blur, SPECTRUM_BACKDROP_BLUR_MAX);
        assert_eq!(active.backdrop_opacity, SPECTRUM_BACKDROP_OPACITY_MIN);
        assert!(!active.track_spectrum_preview);
        // Unspecified fields keep the user's normal settings
        assert_eq!(active.gain, base.gain);
        assert_eq!(active.tilt, base.tilt);
        assert_eq!(active.smoothing, base.smoothing);
        assert_eq!(active.frame_rate, base.frame_rate);

        // When playlist is no longer playing, None restores base settings verbatim
        let restored = resolve_spectrum(base, None);
        assert_eq!(restored, base);
    }

    #[test]
    fn effective_theme_switches_and_restores_without_mutating_user_theme() {
        let user_theme = ThemeChoice::Named("Flexoki Dark".into());
        let playlist_theme = ThemeChoice::Named("Vintage Paper".into());

        assert_eq!(
            resolve_theme(&user_theme, Some(&playlist_theme)),
            ThemeChoice::Named("Vintage Paper".into())
        );
        assert_eq!(resolve_theme(&user_theme, None), user_theme);
    }

    #[test]
    fn active_playlist_id_requires_playlist_source_current_track_and_active_playback() {
        assert_eq!(
            resolve_active_playlist_id(QueueSource::Playlist(7), true, true),
            Some(7)
        );
        // Paused or stopped restores normal settings
        assert_eq!(
            resolve_active_playlist_id(QueueSource::Playlist(7), true, false),
            None
        );
        // Empty queue / ended track restores normal settings
        assert_eq!(
            resolve_active_playlist_id(QueueSource::Playlist(7), false, true),
            None
        );
        // Playing AllTracks or Album/Artist/Liked restores normal settings
        assert_eq!(
            resolve_active_playlist_id(QueueSource::AllTracks, true, true),
            None
        );
        assert_eq!(
            resolve_active_playlist_id(QueueSource::Unknown, true, true),
            None
        );
    }
}
