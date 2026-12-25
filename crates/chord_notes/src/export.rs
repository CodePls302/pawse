//! What goes into the exported `.mid` file, and its name.

use std::collections::HashSet;

use spectrum::harmony::{HarmonyAnalysis, InstrumentClass};
use spectrum::midi::MidiExportOptions;

/// What the user wants in the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportChoice {
    pub chords: bool,
    /// Fast Mode's single Notes / Melody track.
    pub notes: bool,
    pub quantize: bool,
    /// Instruments switched off for export (all detected ones export by default).
    pub excluded: HashSet<InstrumentClass>,
}

impl Default for ExportChoice {
    fn default() -> Self {
        Self {
            chords: true,
            notes: true,
            quantize: false,
            excluded: HashSet::new(),
        }
    }
}

impl ExportChoice {
    /// Export options from the current toggles. With per-instrument tracks, the
    /// instrument switches decide which tracks are written.
    pub fn options(&self, analysis: &HarmonyAnalysis) -> MidiExportOptions {
        if analysis.instruments.is_empty() {
            return MidiExportOptions {
                include_chords: self.chords,
                include_notes: self.notes,
                quantize: self.quantize,
                ..Default::default()
            };
        }
        let selected: Vec<InstrumentClass> = analysis
            .instruments
            .iter()
            .map(|t| t.class)
            .filter(|c| !self.excluded.contains(c))
            .collect();
        MidiExportOptions {
            include_chords: self.chords,
            include_notes: !selected.is_empty(),
            include_instruments: Some(selected),
            quantize: self.quantize,
            ..Default::default()
        }
    }
}

pub fn has_exportable_tracks(analysis: &HarmonyAnalysis, opts: &MidiExportOptions) -> bool {
    let notes = opts.include_notes
        && (analysis.instruments.is_empty()
            || opts
                .include_instruments
                .as_ref()
                .is_none_or(|list| !list.is_empty()));
    opts.include_chords || notes
}

/// The name proposed for the file with the chords and notes of `title`.
pub fn midi_file_name(title: &str) -> String {
    format!("{}.mid", sanitize_filename(title))
}

fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "pawse-chords".to_string()
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use spectrum::harmony::{
        DetectedInstrumentTrack, DetectedKey, DetectedNote, KeyMode, TranscriptionEngine,
    };

    use super::*;

    fn analysis(classes: &[InstrumentClass]) -> HarmonyAnalysis {
        let note = DetectedNote {
            midi: 60,
            start_s: 0.,
            duration_s: 1.,
            velocity: 90,
        };
        HarmonyAnalysis {
            duration_s: 1.,
            bpm: 120.,
            key: DetectedKey {
                root: 0,
                mode: KeyMode::Major,
                confidence: 1.,
            },
            chords: Vec::new(),
            notes: vec![note.clone()],
            instruments: classes
                .iter()
                .map(|&class| DetectedInstrumentTrack::new(class, vec![note.clone()]))
                .collect(),
            engine: TranscriptionEngine::FastHarmonyOnly,
        }
    }

    #[test]
    fn without_instruments_the_notes_switch_counts() {
        let plain = analysis(&[]);
        let mut choice = ExportChoice::default();
        assert!(has_exportable_tracks(&plain, &choice.options(&plain)));
        choice.chords = false;
        assert!(has_exportable_tracks(&plain, &choice.options(&plain)));
        choice.notes = false;
        assert!(!has_exportable_tracks(&plain, &choice.options(&plain)));
    }

    #[test]
    fn with_instruments_theirs_do() {
        let band = analysis(&[InstrumentClass::Bass, InstrumentClass::Drums]);
        let mut choice = ExportChoice {
            chords: false,
            notes: false,
            ..ExportChoice::default()
        };
        choice.excluded.insert(InstrumentClass::Drums);
        let options = choice.options(&band);
        assert_eq!(
            options.include_instruments,
            Some(vec![InstrumentClass::Bass])
        );
        assert!(has_exportable_tracks(&band, &options));
        choice.excluded.insert(InstrumentClass::Bass);
        assert!(!has_exportable_tracks(&band, &choice.options(&band)));
    }

    #[test]
    fn a_file_name_is_one_any_system_takes() {
        assert_eq!(midi_file_name("AC/DC: Live?"), "AC_DC_ Live_.mid");
        assert_eq!(midi_file_name(" ... "), "pawse-chords.mid");
    }
}
