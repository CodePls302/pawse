//! Bit-perfect output on a USB DAC: the samples in the form it takes, and the honest answer to
//! whether it really gets the file's data.
//!
//! Java knows what Android says about the way out, `Exact.java`. What Pawse itself does to the
//! sound is known here. Only if neither has anything to report is the output called
//! bit-perfect.

use app_core::bit_perfect::{explain, khz};
use audio_sink::{BitPerfectIssue, BitPerfectStatus, UNITY_VOLUME_TOLERANCE};
use i18n::{bit_perfect_strings, phone_text};
use serde_json::{Value, json};

use crate::app::App;
use crate::commands::{Answer, Args};
use crate::player::Signal;

/// Write `samples` as little-endian integers of `width` bytes. What came from integers of that
/// size or a smaller one comes out as it was. Returns the bytes written.
pub fn pack(samples: &[f32], width: usize, out: &mut [u8]) -> usize {
    let width = width.clamp(1, 4);
    let full = f64::from(1u32 << (width * 8 - 1));
    let count = samples.len().min(out.len() / width);
    for (sample, bytes) in samples.iter().zip(out.chunks_exact_mut(width)) {
        let value = (f64::from(*sample) * full).round();
        let value = value.clamp(-full, full - 1.) as i32;
        bytes.copy_from_slice(&value.to_le_bytes()[..width]);
    }
    count * width
}

/// What Pawse does to the sound before anybody else can.
fn own_issues(signal: &Signal, bits: u8) -> (Vec<BitPerfectIssue>, Vec<&'static str>) {
    let mut issues = Vec::new();
    let mut more = Vec::new();
    let format = &signal.format;
    let source = format.dsd_rate.unwrap_or(format.sample_rate);
    if source != signal.rate {
        issues.push(BitPerfectIssue::SampleRateMismatch {
            source,
            device: signal.rate,
        });
    }
    if format.lossy {
        more.push("exact_lossy");
    } else if format.bit_depth > bits.min(24) {
        issues.push(BitPerfectIssue::BitDepthExceedsContainer {
            source: format.bit_depth,
        });
    }
    if format.folded {
        more.push("exact_folded");
    }
    if signal.equalized {
        issues.push(BitPerfectIssue::Equalizer);
    }
    if signal.normalized {
        issues.push(BitPerfectIssue::Normalization);
    }
    if signal.crossfades {
        more.push("exact_crossfade");
    }
    (issues, more)
}

/// `why` is what stands in the way outside of Pawse, from `Exact.java`; `bits` is what the
/// DAC gets per sample.
pub fn state(app: &App, args: &Args) -> Answer {
    let s = bit_perfect_strings();
    let signal = app.player.signal();
    let mut issues = Vec::new();
    let mut own: Vec<(String, String)> = Vec::new();
    let why = args.maybe_text("why");
    if let Some(why) = why {
        let device = args.maybe_text("device").unwrap_or("USB");
        let rate = khz(signal
            .as_ref()
            .map_or(0, |signal| signal.format.sample_rate));
        let label = match why {
            "refused" => phone_text("exact_refused_t", &[device]),
            "rate" => phone_text("exact_rate_t", &[device, &rate]),
            why => phone_text(&format!("exact_{why}"), &[]),
        };
        own.push((label, phone_text(&format!("exact_{why}_desc"), &[])));
    } else {
        // Otherwise the sound does not go where this volume counts.
        let volume = args.get("volume").and_then(Value::as_f64).unwrap_or(0.) as f32;
        if args.on("muted") {
            issues.push(BitPerfectIssue::SystemMuted);
        } else if volume < 1. - UNITY_VOLUME_TOLERANCE {
            issues.push(BitPerfectIssue::SystemVolumeNotUnity { current: volume });
        }
    }
    match &signal {
        Some(signal) => {
            let bits = args.index("bits").unwrap_or(24).min(32) as u8;
            let (found, more) = own_issues(signal, bits);
            issues.extend(found);
            for name in more {
                let detail = phone_text(&format!("{name}_desc"), &[]);
                own.push((phone_text(name, &[]), detail));
            }
        }
        // Without a track the way out still can be the whole answer.
        None if own.is_empty() => issues = vec![BitPerfectIssue::NoSource],
        None => {}
    }
    let perfect = own.is_empty() && issues.is_empty();
    let loaded = signal.is_some();
    let explained = explain(&BitPerfectStatus { issues }, false);
    let listed = explained.issues.iter().map(|issue| {
        let details: Vec<&str> = issue.details.iter().map(|text| text.as_ref()).collect();
        (issue.label.to_string(), details.join("\n"))
    });
    let listed: Vec<Value> = own
        .iter()
        .cloned()
        .chain(listed)
        .map(|(label, detail)| json!([label, detail]))
        .collect();
    let status = if listed.is_empty() {
        explained.status.to_string()
    } else {
        s.status_issues.to_string()
    };
    Ok(json!({
        "perfect": perfect,
        "loaded": loaded,
        "title": if perfect { s.bit_perfect.as_ref() } else { s.not_bit_perfect.as_ref() },
        "about": [s.about.as_ref(), &phone_text("exact_about", &[])],
        "status": status,
        "issues": listed,
        "note": if listed.is_empty() { "" } else { s.not_an_error.as_ref() },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream::SourceFormat;
    use audio_common::{AudioSamples, I24};

    fn flac(bit_depth: u8) -> Signal {
        Signal {
            format: SourceFormat {
                sample_rate: 96_000,
                bit_depth,
                ..SourceFormat::default()
            },
            rate: 96_000,
            equalized: false,
            normalized: false,
            crossfades: false,
        }
    }

    #[test]
    fn every_sample_comes_out_as_it_went_in() {
        let all: Vec<i16> = (i16::MIN..=i16::MAX).collect();
        let mut floats = Vec::new();
        AudioSamples::S16(all.clone()).to_f32_into(&mut floats);
        let mut bytes = vec![0; all.len() * 4];
        assert_eq!(pack(&floats, 2, &mut bytes), all.len() * 2);
        let out = bytes.as_chunks::<2>().0[..all.len()].iter();
        assert!(
            out.zip(&all)
                .all(|(out, all)| i16::from_le_bytes(*out) == *all)
        );
        // The same numbers in more bits are followed by zeros.
        assert_eq!(pack(&floats, 4, &mut bytes), all.len() * 4);
        let out = bytes.as_chunks::<4>().0.iter();
        assert!(
            out.zip(&all)
                .all(|(out, all)| i32::from_le_bytes(*out) == i32::from(*all) << 16)
        );
    }

    #[test]
    fn neither_do_24_bits_lose_any() {
        let step = 1237;
        let all: Vec<i32> = (-(1 << 23)..1 << 23).step_by(step).collect();
        let mut floats = Vec::new();
        AudioSamples::S24(all.iter().map(|&v| I24::new(v)).collect()).to_f32_into(&mut floats);
        let mut bytes = vec![0; all.len() * 3];
        pack(&floats, 3, &mut bytes);
        for (out, all) in bytes.as_chunks::<3>().0.iter().zip(&all) {
            let value = i32::from_le_bytes([0, out[0], out[1], out[2]]) >> 8;
            assert_eq!(value, *all);
        }
    }

    #[test]
    fn what_is_too_loud_is_cut_off_and_not_wrapped_around() {
        let mut bytes = [0; 4];
        pack(&[1.5, -1.5], 2, &mut bytes);
        assert_eq!(bytes, [0xff, 0x7f, 0x00, 0x80]);
    }

    #[test]
    fn whatever_changes_the_sound_is_named() {
        let clean = |signal: &Signal, bits| {
            let (issues, more) = own_issues(signal, bits);
            issues.is_empty() && more.is_empty()
        };
        assert!(clean(&flac(16), 16));
        assert!(clean(&flac(24), 32));
        assert!(!clean(&flac(24), 16));
        // It went through 32-bit floats.
        assert!(!clean(&flac(32), 32));
        let changed: [fn(&mut Signal); 7] = [
            |s| s.equalized = true,
            |s| s.normalized = true,
            |s| s.crossfades = true,
            |s| s.rate = 48_000,
            |s| s.format.lossy = true,
            |s| s.format.folded = true,
            |s| s.format.dsd_rate = Some(2_822_400),
        ];
        for change in changed {
            let mut signal = flac(16);
            change(&mut signal);
            assert!(!clean(&signal, 32), "{signal:?}");
        }
    }
}
