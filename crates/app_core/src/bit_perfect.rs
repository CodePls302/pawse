//! Whether what is heard is what the file says, in words: the explanation behind the
//! bit-perfect indicator.

use audio_sink::{BitPerfectIssue, BitPerfectStatus};
use i18n::{SharedString, bit_perfect_strings, normalization_strings};

pub struct Explanation {
    pub intro: [SharedString; 2],
    pub status: SharedString,
    pub issues: Vec<IssueText>,
    pub footnote: Option<SharedString>,
}

pub struct IssueText {
    pub label: SharedString,
    pub details: Vec<SharedString>,
}

pub fn tooltip(status: &BitPerfectStatus, native_rate: bool) -> SharedString {
    let s = bit_perfect_strings();
    let mut text = String::new();
    if status.is_bit_perfect() {
        text.push_str(&s.bit_perfect);
    } else if nothing_loaded(status) {
        text.push_str(&s.no_source);
    } else {
        text.push_str(&s.not_bit_perfect);
        for issue in &status.issues {
            text.push_str("\n• ");
            text.push_str(&issue_label(issue, native_rate));
        }
    }
    text.push('\n');
    text.push_str(&s.click_for_details);
    text.into()
}

/// `native_rate` if this system has a native sample rate mode in place of an exclusive one.
pub fn explain(status: &BitPerfectStatus, native_rate: bool) -> Explanation {
    let s = bit_perfect_strings();
    let mode = if native_rate {
        &s.about_native_rate
    } else {
        &s.about_exclusive
    };
    let intro = [s.about.clone(), mode.clone()];
    if status.is_bit_perfect() || nothing_loaded(status) {
        let status = if status.is_bit_perfect() {
            s.status_ok.clone()
        } else {
            s.no_source_desc.clone()
        };
        return Explanation {
            intro,
            status,
            issues: Vec::new(),
            footnote: None,
        };
    }
    Explanation {
        intro,
        status: s.status_issues.clone(),
        issues: status
            .issues
            .iter()
            .map(|issue| IssueText {
                label: issue_label(issue, native_rate),
                details: issue_details(issue),
            })
            .collect(),
        footnote: Some(s.not_an_error.clone()),
    }
}

pub fn nothing_loaded(status: &BitPerfectStatus) -> bool {
    matches!(status.issues.as_slice(), [BitPerfectIssue::NoSource])
}

pub fn issue_label(issue: &BitPerfectIssue, native_rate: bool) -> SharedString {
    let s = bit_perfect_strings();
    match issue {
        BitPerfectIssue::NotExclusive if native_rate => s.native_rate_off.clone(),
        BitPerfectIssue::NotExclusive => s.not_exclusive.clone(),
        BitPerfectIssue::SystemVolumeNotUnity { current } => {
            s.system_volume((current * 100.).round() as u32).into()
        }
        BitPerfectIssue::SystemMuted => s.system_muted.clone(),
        BitPerfectIssue::SampleRateMismatch { source, device } => {
            s.sample_rate(&khz(*source), &khz(*device)).into()
        }
        BitPerfectIssue::BitDepthExceedsContainer { source } => s.bit_depth(*source).into(),
        BitPerfectIssue::Equalizer => s.equalizer.clone(),
        BitPerfectIssue::Normalization => normalization_strings().bit_perfect.clone(),
        BitPerfectIssue::NoSource => s.no_source.clone(),
    }
}

pub fn issue_details(issue: &BitPerfectIssue) -> Vec<SharedString> {
    let s = bit_perfect_strings();
    match issue {
        BitPerfectIssue::NotExclusive => vec![s.not_exclusive_desc.clone()],
        BitPerfectIssue::SystemVolumeNotUnity { .. } => vec![
            s.system_volume_desc.clone(),
            s.system_volume_caution.clone(),
        ],
        BitPerfectIssue::SystemMuted => vec![s.system_muted_desc.clone()],
        BitPerfectIssue::SampleRateMismatch { .. } => vec![s.sample_rate_desc.clone()],
        BitPerfectIssue::BitDepthExceedsContainer { .. } => vec![s.bit_depth_desc.clone()],
        BitPerfectIssue::Equalizer => vec![s.equalizer_desc.clone()],
        BitPerfectIssue::Normalization => vec![normalization_strings().bit_perfect_desc.clone()],
        BitPerfectIssue::NoSource => vec![s.no_source_desc.clone()],
    }
}

/// `44.1 kHz`.
pub fn khz(hz: u32) -> String {
    if hz.is_multiple_of(1000) {
        format!("{} kHz", hz / 1000)
    } else {
        format!("{:.1} kHz", hz as f32 / 1000.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_rates_read_as_khz() {
        assert_eq!(khz(48_000), "48 kHz");
        assert_eq!(khz(44_100), "44.1 kHz");
        assert_eq!(khz(352_800), "352.8 kHz");
    }

    #[test]
    fn tooltip_names_each_issue_and_points_to_details() {
        let status = BitPerfectStatus {
            issues: vec![
                BitPerfectIssue::SystemVolumeNotUnity { current: 0.5 },
                BitPerfectIssue::SampleRateMismatch {
                    source: 44_100,
                    device: 48_000,
                },
            ],
        };
        assert_eq!(
            tooltip(&status, false).to_string(),
            "Not bit-perfect\n\
             • System volume is at 50%, not 100%\n\
             • The track is 44.1 kHz, but the device runs at 48 kHz\n\
             Click for details"
        );
    }

    #[test]
    fn nothing_loaded_is_not_reported_as_a_problem() {
        let status = BitPerfectStatus {
            issues: vec![BitPerfectIssue::NoSource],
        };
        assert_eq!(
            tooltip(&status, false).to_string(),
            "Nothing is playing yet\nClick for details"
        );
        let explanation = explain(&status, false);
        assert!(explanation.issues.is_empty());
        assert!(explanation.footnote.is_none());
    }
}
