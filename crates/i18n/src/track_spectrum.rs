use crate::SharedString;

named! {
    pub struct TrackSpectrumStrings {
        pub setting_label: SharedString,
        pub setting_desc: SharedString,
        pub toggle_enable: SharedString,
        pub toggle_disable: SharedString,
        pub analyzing: SharedString,
        pub remote_unavailable: SharedString,
        pub missing_unavailable: SharedString,
        pub decode_failed: SharedString,
        pub cached_badge: SharedString,
    }
}

pub fn track_spectrum_strings() -> &'static TrackSpectrumStrings {
    &EN
}

static EN: TrackSpectrumStrings = TrackSpectrumStrings {
    setting_label: SharedString::new_static("Track scroll spectral graph"),
    setting_desc: SharedString::new_static(
        "Show a compact frequency spectrogram for the highlighted track as you hover or scroll through track lists.",
    ),
    toggle_enable: SharedString::new_static("Show spectral graph"),
    toggle_disable: SharedString::new_static("Hide spectral graph"),
    analyzing: SharedString::new_static("Analyzing spectrum…"),
    remote_unavailable: SharedString::new_static(
        "Stream-only track · spectral graph requires local audio",
    ),
    missing_unavailable: SharedString::new_static("Audio file unavailable"),
    decode_failed: SharedString::new_static("Could not decode audio for spectral preview"),
    cached_badge: SharedString::new_static("CACHED"),
};
