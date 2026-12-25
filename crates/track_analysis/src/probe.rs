//! What only the file itself can tell about a track.

use std::path::Path;

use audio_common::AudioSource;
use audio_decoder::{Codec, Decoder};

/// What the file says about itself; `None` fields were not readable.
#[derive(Default)]
pub struct Probe {
    pub codec: Option<Codec>,
    pub sample_rate: Option<u32>,
    pub bit_depth: Option<u8>,
    pub dsd_rate: Option<u32>,
    pub size: Option<u64>,
}

pub fn probe(path: &Path) -> Probe {
    let size = std::fs::metadata(path).ok().map(|meta| meta.len());
    let Ok(decoder) = Decoder::open(path) else {
        return Probe {
            size,
            ..Probe::default()
        };
    };
    let params = decoder.params();
    Probe {
        codec: Some(decoder.codec()),
        sample_rate: Some(params.sample_rate).filter(|rate| *rate > 0),
        bit_depth: Some(params.bit_depth).filter(|depth| *depth > 0),
        dsd_rate: params.dsd_rate,
        size,
    }
}

/// Display name of a codec the decoder told apart; `None` for `Other` (the suffix stands).
pub fn codec_label(codec: Codec) -> Option<&'static str> {
    Some(match codec {
        Codec::Mp3 => "MP3",
        Codec::Aac => "AAC",
        Codec::Alac => "ALAC",
        Codec::Flac => "FLAC",
        Codec::Vorbis => "Ogg Vorbis",
        Codec::Opus => "Opus",
        Codec::Pcm => "PCM",
        Codec::Ape => "APE",
        Codec::Dsd => "DSD",
        Codec::Other => return None,
    })
}

/// Bit depth is a property of lossless audio only; a lossy decoder reports the depth it
/// decodes to, which says nothing about the file.
pub fn is_lossless(codec: Codec) -> bool {
    matches!(
        codec,
        Codec::Alac | Codec::Flac | Codec::Pcm | Codec::Ape | Codec::Dsd
    )
}

/// `44.1 kHz`, `48 kHz`, `88.2 kHz`, `352.8 kHz`.
pub fn fmt_sample_rate(rate: u32) -> String {
    let khz = rate / 1000;
    let rest = rate % 1000;
    if rest == 0 {
        return format!("{khz} kHz");
    }
    let fraction = format!("{rest:03}");
    format!("{khz}.{} kHz", fraction.trim_end_matches('0'))
}

#[cfg(test)]
mod tests {
    use super::{Codec, codec_label, fmt_sample_rate, is_lossless};

    #[test]
    fn sample_rates_read_as_khz() {
        assert_eq!(fmt_sample_rate(44_100), "44.1 kHz");
        assert_eq!(fmt_sample_rate(48_000), "48 kHz");
        assert_eq!(fmt_sample_rate(88_200), "88.2 kHz");
        assert_eq!(fmt_sample_rate(352_800), "352.8 kHz");
        assert_eq!(fmt_sample_rate(11_025), "11.025 kHz");
    }

    #[test]
    fn bit_depth_only_for_lossless() {
        assert!(is_lossless(Codec::Flac));
        assert!(is_lossless(Codec::Alac));
        assert!(!is_lossless(Codec::Mp3));
        assert!(!is_lossless(Codec::Opus));
        assert!(!is_lossless(Codec::Other));
    }

    #[test]
    fn unknown_codec_keeps_the_suffix() {
        assert_eq!(codec_label(Codec::Other), None);
        assert_eq!(codec_label(Codec::Flac), Some("FLAC"));
    }
}
