//! Chord & Note Detection + Standard MIDI (`.mid`) Export tool page.
//!
//! Accessible from:
//! - Tools screen (`Chords & MIDI` page)
//! - App menu bar (`View` -> `Chord & Note Detector (MIDI)…`)
//! - Track right-click context menu (`Detect Chords & Notes (MIDI)…`)
//! - Cover view & Now Playing right-click menus
//!
//! Two analysis modes: **Multi-Instrument AI** (YourMT3+ neural transcription into
//! per-instrument tracks, one-time ~190 MB model download) and **Fast Mode**
//! (the built-in chord & basic note analyzer, instant and offline).

pub mod decode;

use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, Axis, Bounds, Context, Entity, FontWeight, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Task, Window, canvas, div,
    fill, point, px, size,
};
use gpui_component::button::ButtonGroup;
use gpui_component::notification::Notification;
use gpui_component::{
    Disableable, Selectable, Sizable, WindowExt,
    button::{Button, ButtonVariants},
    h_flex,
    switch::Switch,
    v_flex,
};
use music_library::Track;
use spectrum::harmony::{
    DetectedInstrumentTrack, HarmonyAnalysis, InstrumentClass, MAX_MIDI_NOTE, MIN_MIDI_NOTE,
    TranscriptionEngine, midi_note_name,
};
use spectrum::midi::{MidiExportOptions, encode_smf};

use decode::{AnalysisMode, AnalysisProgress};
use ui_components::settings::{SettingField, SettingGroup, SettingItem, SettingPage};

use crate::services::Services;
use crate::theme_colors::Colors;

/// Target audio source being analyzed or ready for analysis.
#[derive(Clone, Debug)]
pub struct AnalysisTarget {
    pub title: SharedString,
    pub subtitle: Option<SharedString>,
    pub local_path: Option<PathBuf>,
    pub start_offset_ms: i32,
    pub duration_ms: Option<i64>,
}

impl AnalysisTarget {
    pub fn from_track(track: &Track, cx: &App) -> Self {
        let services = cx.global::<Services>();
        let local_path = track.local_file().map(PathBuf::from).or_else(|| {
            services
                .remote_media
                .cached(std::path::Path::new(&track.path))
        });
        let artists = services.library.unique_track_artists(track.id);
        let subtitle = if !artists.is_empty() {
            Some(
                artists
                    .into_iter()
                    .map(|(_, name)| name)
                    .collect::<Vec<_>>()
                    .join(", ")
                    .into(),
            )
        } else {
            track
                .local_file()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned().into())
        };
        Self {
            title: track.title.clone().into(),
            subtitle,
            local_path,
            start_offset_ms: track.start_offset_ms,
            duration_ms: track.duration_ms,
        }
    }

    pub fn from_file(path: PathBuf) -> Self {
        let title = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Audio File".to_string());
        let subtitle = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned().into());
        Self {
            title: title.into(),
            subtitle,
            local_path: Some(path),
            start_offset_ms: 0,
            duration_ms: None,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Phase {
    Idle,
    Running {
        progress_permille: u32,
        status: SharedString,
    },
    Done(Arc<HarmonyAnalysis>),
    Failed(SharedString),
}

/// Entity state for the Chord & Note Detection + MIDI Export tool.
pub struct ChordMidiState {
    target: Option<AnalysisTarget>,
    phase: Phase,
    mode: AnalysisMode,
    include_chords: bool,
    /// Fast Mode's single Notes / Melody track.
    include_notes: bool,
    quantize: bool,
    /// Instruments switched off for export (all detected ones export by default).
    export_excluded: HashSet<InstrumentClass>,
    /// Instruments hidden in the piano roll via the legend.
    hidden: HashSet<InstrumentClass>,
    cancel: Option<Arc<AtomicBool>>,
    _task: Option<Task<()>>,
    _progress_task: Option<Task<()>>,
}

impl Default for ChordMidiState {
    fn default() -> Self {
        Self {
            target: None,
            phase: Phase::Idle,
            mode: AnalysisMode::default(),
            include_chords: true,
            include_notes: true,
            quantize: false,
            export_excluded: HashSet::new(),
            hidden: HashSet::new(),
            cancel: None,
            _task: None,
            _progress_task: None,
        }
    }
}

/// Distinct, colour-blind-friendly piano-roll colours per instrument
/// (Okabe–Ito for the common classes, extended for the rest).
fn instrument_color(class: InstrumentClass) -> gpui::Hsla {
    let hex = match class {
        InstrumentClass::AcousticPiano => 0x0072B2,
        InstrumentClass::ElectricPiano => 0x56B4E9,
        InstrumentClass::GuitarClean => 0x009E73,
        InstrumentClass::GuitarDistortion => 0xD55E00,
        InstrumentClass::Bass => 0xE69F00,
        InstrumentClass::Organ => 0xC9B400,
        InstrumentClass::Strings => 0xCC79A7,
        InstrumentClass::Brass => 0xB8860B,
        InstrumentClass::Reed => 0x8C564B,
        InstrumentClass::Drums => 0x8E8E8E,
        InstrumentClass::Pipe => 0x17BECF,
        InstrumentClass::ChromaticPercussion => 0x9AAB1F,
        InstrumentClass::SynthLead => 0xE377C2,
        InstrumentClass::SynthPad => 0x9467BD,
        InstrumentClass::Vocal => 0xFF6F61,
        InstrumentClass::Other => 0x7F7F7F,
    };
    gpui::rgb(hex).into()
}

fn format_megabytes(bytes: u64) -> String {
    format!("{} MB", (bytes as f64 / 1_000_000.0).round() as u64)
}

impl ChordMidiState {
    pub fn set_mode(&mut self, mode: AnalysisMode, cx: &mut Context<Self>) {
        if self.mode != mode {
            self.mode = mode;
            cx.notify();
        }
    }

    pub fn cancel_running(&mut self, cx: &mut Context<Self>) {
        if let Some(flag) = self.cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
        self._task = None;
        self._progress_task = None;
        if matches!(self.phase, Phase::Running { .. }) {
            self.phase = Phase::Idle;
            cx.notify();
        }
    }

    pub fn analyze_current_track(&mut self, cx: &mut Context<Self>) {
        let current = {
            let queue = cx.global::<Services>().playback_queue.borrow();
            queue.current_track().cloned()
        };
        match current {
            Some(track) => self.analyze_track(Rc::new(track), cx),
            None => {
                self.cancel_running(cx);
                self.target = None;
                self.phase = Phase::Failed(SharedString::new_static(
                    "No track is currently playing. Play a local track or pick an audio file below.",
                ));
                cx.notify();
            }
        }
    }

    pub fn analyze_track(&mut self, track: Rc<Track>, cx: &mut Context<Self>) {
        let target = AnalysisTarget::from_track(&track, cx);
        self.start_analysis(target, cx);
    }

    pub fn analyze_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let target = AnalysisTarget::from_file(path);
        self.start_analysis(target, cx);
    }

    fn start_analysis(&mut self, target: AnalysisTarget, cx: &mut Context<Self>) {
        self.cancel_running(cx);

        let Some(path) = target.local_path.clone() else {
            self.target = Some(target);
            self.phase = Phase::Failed(SharedString::new_static(
                "This track is streamed from a remote service and is not cached locally. \
                 Chord & Note Detection requires a local audio file — pick a local track or choose an audio file.",
            ));
            cx.notify();
            return;
        };

        let start_offset_ms = target.start_offset_ms;
        let duration_ms = target.duration_ms;
        let mode = self.mode;
        self.target = Some(target);
        let progress = Arc::new(AnalysisProgress::default());
        progress.permille.store(10, Ordering::Relaxed);
        self.phase = Phase::Running {
            progress_permille: 10,
            status: progress.status_text().into(),
        };

        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(cancel.clone());

        let progress_poll = progress.clone();
        let cancel_poll = cancel.clone();
        self._progress_task = Some(cx.spawn(async move |this, cx| {
            while !cancel_poll.load(Ordering::Relaxed) {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                let pct = progress_poll.permille.load(Ordering::Relaxed);
                let text = progress_poll.status_text();
                let keep_going = this
                    .update(cx, |state, cx| match &mut state.phase {
                        Phase::Running {
                            progress_permille,
                            status,
                        } => {
                            if *progress_permille != pct || status.as_ref() != text {
                                *progress_permille = pct;
                                *status = text.into();
                                cx.notify();
                            }
                            true
                        }
                        _ => false,
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));

        let cancel_worker = cancel.clone();
        let progress_worker = progress.clone();
        self._task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    decode::analyze_local_file_with_mode(
                        &path,
                        start_offset_ms,
                        duration_ms,
                        mode,
                        &progress_worker,
                        &cancel_worker,
                    )
                })
                .await;

            let _ = this.update(cx, |state, cx| {
                // Ignore stale results if cancelled or replaced by a newer run.
                let is_same = state
                    .cancel
                    .as_ref()
                    .is_some_and(|c| Arc::ptr_eq(c, &cancel));
                if !is_same {
                    return;
                }
                state.cancel = None;
                state._task = None;
                state._progress_task = None;
                match result {
                    Ok(analysis) => {
                        state.export_excluded.clear();
                        state.hidden.clear();
                        state.phase = Phase::Done(Arc::new(analysis));
                    }
                    Err(decode::DecodeAnalyzeError::Cancelled) => {
                        state.phase = Phase::Idle;
                    }
                    Err(err) => {
                        state.phase = Phase::Failed(SharedString::from(err.to_string()));
                    }
                }
                cx.notify();
            });
        }));

        cx.notify();
    }

    pub fn pick_audio_file(entity: Entity<Self>, cx: &mut App) {
        cx.spawn(async move |cx| {
            let Some(picked) = rfd::AsyncFileDialog::new()
                .add_filter(
                    "Audio Files",
                    &[
                        "flac", "mp3", "wav", "ogg", "opus", "m4a", "aac", "aiff", "alac",
                    ],
                )
                .pick_file()
                .await
            else {
                return;
            };
            let path = picked.path().to_path_buf();
            entity.update(cx, |state, cx| {
                state.analyze_file(path, cx);
            });
        })
        .detach();
    }

    pub fn export_midi(entity: Entity<Self>, window: &mut Window, cx: &mut App) {
        let (analysis, title, opts) = {
            let state = entity.read(cx);
            let Phase::Done(analysis) = &state.phase else {
                return;
            };
            let title = state
                .target
                .as_ref()
                .map(|t| t.title.to_string())
                .unwrap_or_else(|| "pawse-chords".to_string());
            let opts = state.export_options(analysis);
            (analysis.clone(), title, opts)
        };
        if !has_exportable_tracks(&analysis, &opts) {
            window.push_notification(
                Notification::warning(
                    "Enable at least one MIDI track (Chords, Notes or an instrument) to export.",
                ),
                cx,
            );
            return;
        }
        let suggested = format!("{}.mid", sanitize_filename(&title));
        let midi_bytes = encode_smf(&analysis, &title, opts);
        let handle = window.window_handle();

        cx.spawn(async move |cx| {
            let Some(picked) = rfd::AsyncFileDialog::new()
                .add_filter("Standard MIDI File", &["mid", "midi"])
                .set_file_name(&suggested)
                .save_file()
                .await
            else {
                return;
            };
            let name = picked.file_name();
            match picked.write(&midi_bytes).await {
                Ok(()) => {
                    let _ = handle.update(cx, |_, window, cx| {
                        window.push_notification(
                            Notification::success(format!("Exported MIDI to {name}")),
                            cx,
                        );
                    });
                }
                Err(e) => {
                    log::warn!("chord_midi: export {name}: {e}");
                    let _ = handle.update(cx, |_, window, cx| {
                        window.push_notification(
                            Notification::error(format!("Could not save {name}: {e}")),
                            cx,
                        );
                    });
                }
            }
        })
        .detach();
    }
}

impl ChordMidiState {
    /// Export options from the current toggles. With per-instrument tracks, the
    /// instrument switches decide which tracks are written.
    fn export_options(&self, analysis: &HarmonyAnalysis) -> MidiExportOptions {
        if analysis.instruments.is_empty() {
            return MidiExportOptions {
                include_chords: self.include_chords,
                include_notes: self.include_notes,
                quantize: self.quantize,
                ..Default::default()
            };
        }
        let selected: Vec<InstrumentClass> = analysis
            .instruments
            .iter()
            .map(|t| t.class)
            .filter(|c| !self.export_excluded.contains(c))
            .collect();
        MidiExportOptions {
            include_chords: self.include_chords,
            include_notes: !selected.is_empty(),
            include_instruments: Some(selected),
            quantize: self.quantize,
            ..Default::default()
        }
    }
}

fn has_exportable_tracks(analysis: &HarmonyAnalysis, opts: &MidiExportOptions) -> bool {
    let notes = opts.include_notes
        && (analysis.instruments.is_empty()
            || opts
                .include_instruments
                .as_ref()
                .is_none_or(|list| !list.is_empty()));
    opts.include_chords || notes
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

fn format_timestamp(secs: f32) -> String {
    let total = secs.max(0.0);
    let mins = (total / 60.0).floor() as u32;
    let rem = total - (mins as f32 * 60.0);
    format!("{mins:02}:{rem:04.1}")
}

fn format_duration_short(secs: f32) -> String {
    let total = secs.max(0.0).round() as u32;
    let mins = total / 60;
    let rem = total % 60;
    format!("{mins}:{rem:02}")
}

/// Build the `ToolsView` SettingPage for Chord & Note Detection + MIDI Export.
pub fn page(state: Entity<ChordMidiState>) -> SettingPage {
    let source_state = state.clone();
    let results_state = state.clone();
    let export_state = state.clone();

    SettingPage::new(SharedString::new_static("Chords & MIDI"))
        .group(
            SettingGroup::new()
                .title(SharedString::new_static("Chord & Note Detector"))
                .description(SharedString::new_static(
                    "Analyze any local track to detect chord progressions, melody notes, musical key, and BPM, then export as a multi-track Standard MIDI (.mid) file.",
                ))
                .item(
                    SettingItem::unlabeled(SettingField::render(move |_window, cx: &mut App| {
                        render_source_controls(source_state.clone(), cx)
                    }))
                    .layout(Axis::Vertical),
                ),
        )
        .group(
            SettingGroup::new()
                .title(SharedString::new_static("Detected Harmony & Notes"))
                .item(
                    SettingItem::unlabeled(SettingField::render(move |_window, cx: &mut App| {
                        render_results(results_state.clone(), cx)
                    }))
                    .layout(Axis::Vertical),
                ),
        )
        .group(
            SettingGroup::new()
                .title(SharedString::new_static("MIDI Export"))
                .item(
                    SettingItem::unlabeled(SettingField::render(move |_window, cx: &mut App| {
                        render_export_controls(export_state.clone(), cx)
                    }))
                    .layout(Axis::Vertical),
                ),
        )
}

fn render_mode_selector(
    entity: Entity<ChordMidiState>,
    mode: AnalysisMode,
    running: bool,
    cx: &mut App,
) -> AnyElement {
    const MODES: [(AnalysisMode, &str); 2] = [
        (
            AnalysisMode::MultiInstrumentAi,
            "Multi-Instrument AI (YourMT3+)",
        ),
        (
            AnalysisMode::FastChordsAndNotes,
            "Fast Mode (Chords & Basic Notes)",
        ),
    ];
    let muted = Colors::muted_foreground(cx);
    let success = Colors::success(cx);

    let group = MODES
        .iter()
        .enumerate()
        .fold(
            ButtonGroup::new("chord-mode").small().disabled(running),
            |group, (ix, &(m, label))| {
                group.child(
                    Button::new(("chord-mode", ix))
                        .label(label)
                        .selected(mode == m),
                )
            },
        )
        .on_click(move |clicks: &Vec<usize>, _, cx| {
            if let Some(&(m, _)) = clicks.first().and_then(|&ix| MODES.get(ix)) {
                entity.update(cx, |s, cx| s.set_mode(m, cx));
            }
        });

    let caption: AnyElement = match mode {
        AnalysisMode::MultiInstrumentAi => {
            let cached = decode::transcription_model_dir()
                .is_some_and(|dir| transcription::models_cached(&dir));
            let badge = if cached {
                div().text_xs().text_color(success).child("✓ Model cached")
            } else {
                div().text_xs().text_color(muted).child(format!(
                    "~{} one-time model download",
                    format_megabytes(transcription::TOTAL_DOWNLOAD_BYTES)
                ))
            };
            h_flex()
                .flex_wrap()
                .gap_2()
                .items_center()
                .child(div().text_xs().text_color(muted).child(
                    "Neural transcription into separate tracks: piano, electric piano, \
                     clean & distorted guitar, bass, strings, drums and more — plus chords, key and BPM.",
                ))
                .child(badge)
                .into_any_element()
        }
        AnalysisMode::FastChordsAndNotes => div()
            .text_xs()
            .text_color(muted)
            .child("Instant and offline: chords, key, BPM and a basic melody line. No download.")
            .into_any_element(),
    };

    v_flex()
        .w_full()
        .gap_1p5()
        .child(group)
        .child(caption)
        .into_any_element()
}

fn render_source_controls(entity: Entity<ChordMidiState>, cx: &mut App) -> AnyElement {
    let (target, phase, mode) = {
        let s = entity.read(cx);
        (s.target.clone(), s.phase.clone(), s.mode)
    };
    let has_current_track = cx
        .global::<Services>()
        .playback_queue
        .borrow()
        .current_track()
        .is_some();
    let running = matches!(phase, Phase::Running { .. });

    let fg = Colors::foreground(cx);
    let muted = Colors::muted_foreground(cx);
    let border = Colors::border(cx);
    let surface = Colors::secondary(cx);
    let primary = Colors::primary(cx);

    let mode_selector = render_mode_selector(entity.clone(), mode, running, cx);
    let e_cur = entity.clone();
    let e_pick = entity.clone();
    let e_cancel = entity.clone();

    let buttons = h_flex()
        .flex_wrap()
        .gap_2()
        .items_center()
        .child(
            Button::new("chord-analyze-current")
                .primary()
                .small()
                .disabled(!has_current_track || running)
                .label("Analyze Current Track")
                .on_click(move |_, _, cx| {
                    e_cur.update(cx, |s, cx| s.analyze_current_track(cx));
                }),
        )
        .child(
            Button::new("chord-pick-file")
                .small()
                .disabled(running)
                .label("Pick Audio File…")
                .on_click(move |_, _, cx| {
                    ChordMidiState::pick_audio_file(e_pick.clone(), cx);
                }),
        )
        .when(running, |row| {
            row.child(
                Button::new("chord-cancel")
                    .ghost()
                    .small()
                    .label("Cancel")
                    .on_click(move |_, _, cx| {
                        e_cancel.update(cx, |s, cx| s.cancel_running(cx));
                    }),
            )
        });

    let target_card = target.map(|t| {
        v_flex()
            .w_full()
            .px_3()
            .py_2()
            .gap_0p5()
            .rounded_md()
            .bg(surface)
            .border_1()
            .border_color(border)
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(fg)
                    .child(t.title),
            )
            .when_some(t.subtitle, |card, sub| {
                card.child(div().text_xs().text_color(muted).child(sub))
            })
    });

    let progress_bar = match &phase {
        Phase::Running {
            progress_permille,
            status,
        } => {
            let pct = (*progress_permille as f32 / 10.0).clamp(0.0, 100.0);
            let frac = (pct / 100.0).clamp(0.02, 1.0);
            Some(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(
                        h_flex()
                            .justify_between()
                            .text_xs()
                            .text_color(muted)
                            .child(status.clone())
                            .child(format!("{pct:.0}%")),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(6.))
                            .rounded_full()
                            .bg(surface)
                            .overflow_hidden()
                            .child(div().h_full().w(gpui::relative(frac)).bg(primary)),
                    ),
            )
        }
        _ => None,
    };

    let error_banner = match &phase {
        Phase::Failed(msg) => Some(
            div()
                .w_full()
                .px_3()
                .py_2()
                .rounded_md()
                .border_1()
                .border_color(Colors::danger(cx).opacity(0.5))
                .bg(Colors::danger(cx).opacity(0.08))
                .text_xs()
                .text_color(fg)
                .child(msg.clone()),
        ),
        _ => None,
    };

    v_flex()
        .w_full()
        .gap_3()
        .child(mode_selector)
        .child(buttons)
        .children(target_card)
        .children(progress_bar)
        .children(error_banner)
        .into_any_element()
}

/// Legend / filter chips: colour swatch, name, MIDI channel and note count per
/// detected instrument; clicking one hides or shows it in the piano roll.
fn render_instrument_legend(
    entity: Entity<ChordMidiState>,
    instruments: &[DetectedInstrumentTrack],
    hidden: &HashSet<InstrumentClass>,
    cx: &mut App,
) -> AnyElement {
    let fg = Colors::foreground(cx);
    let muted = Colors::muted_foreground(cx);
    let border = Colors::border(cx);
    let surface = Colors::secondary(cx);

    let mut row = h_flex().flex_wrap().gap_1p5().items_center();
    for track in instruments {
        let class = track.class;
        let visible = !hidden.contains(&class);
        let color = instrument_color(class);
        let e = entity.clone();
        row = row.child(
            h_flex()
                .id(("chord-legend", track.midi_channel as usize))
                .gap_1p5()
                .items_center()
                .px_2()
                .py_1()
                .rounded_md()
                .border_1()
                .border_color(if visible { color.opacity(0.65) } else { border })
                .bg(if visible {
                    color.opacity(0.10)
                } else {
                    surface
                })
                .cursor_pointer()
                .when(!visible, |chip| chip.opacity(0.55))
                .child(div().size(px(10.)).rounded_sm().bg(if visible {
                    color
                } else {
                    color.opacity(0.35)
                }))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(fg)
                        .child(class.label()),
                )
                .child(div().text_xs().text_color(muted).child(format!(
                    "Ch {} · {} {}",
                    track.midi_channel + 1,
                    track.notes.len(),
                    if track.is_drum { "hits" } else { "notes" }
                )))
                .on_click(move |_, _, cx| {
                    e.update(cx, |s, cx| {
                        if !s.hidden.remove(&class) {
                            s.hidden.insert(class);
                        }
                        cx.notify();
                    });
                }),
        );
    }
    row.into_any_element()
}

fn render_results(entity: Entity<ChordMidiState>, cx: &mut App) -> AnyElement {
    let (phase, hidden) = {
        let s = entity.read(cx);
        (s.phase.clone(), s.hidden.clone())
    };
    let fg = Colors::foreground(cx);
    let muted = Colors::muted_foreground(cx);
    let border = Colors::border(cx);
    let surface = Colors::secondary(cx);
    let primary = Colors::primary(cx);

    let Phase::Done(analysis) = phase else {
        let hint = match phase {
            Phase::Running { .. } => "Analysis in progress…",
            _ => "Choose a track or audio file above to inspect its chords, notes, key, and BPM.",
        };
        return div()
            .w_full()
            .py_3()
            .text_xs()
            .text_color(muted)
            .child(hint)
            .into_any_element();
    };

    let stat_pill = |label: &'static str, value: String| {
        v_flex()
            .px_3()
            .py_1p5()
            .rounded_md()
            .bg(surface)
            .border_1()
            .border_color(border)
            .child(div().text_xs().text_color(muted).child(label))
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(fg)
                    .child(value),
            )
    };

    let stats_row = h_flex()
        .flex_wrap()
        .gap_2()
        .child(stat_pill("Estimated Key", analysis.key.label()))
        .child(stat_pill(
            "Estimated BPM",
            format!("{:.0} BPM", analysis.bpm),
        ))
        .child(stat_pill("Chords", analysis.chords.len().to_string()))
        .child(stat_pill("Notes", analysis.notes.len().to_string()))
        .when(!analysis.instruments.is_empty(), |row| {
            row.child(stat_pill(
                "Instruments",
                analysis.instruments.len().to_string(),
            ))
        })
        .child(stat_pill(
            "Duration",
            format_duration_short(analysis.duration_s),
        ))
        .child(stat_pill(
            "Engine",
            match analysis.engine {
                TranscriptionEngine::MultiInstrumentNeural => "YourMT3+".to_string(),
                TranscriptionEngine::FastHarmonyOnly => "Fast".to_string(),
            },
        ));

    let legend = (!analysis.instruments.is_empty())
        .then(|| render_instrument_legend(entity.clone(), &analysis.instruments, &hidden, cx));

    // Visual piano-roll + chord timeline canvas
    let roll_analysis = analysis.clone();
    let roll_hidden = hidden;
    let roll_height = if analysis.instruments.is_empty() {
        148.
    } else {
        220.
    };
    let roll = div()
        .w_full()
        .h(px(roll_height))
        .rounded_md()
        .bg(surface)
        .border_1()
        .border_color(border)
        .overflow_hidden()
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, (), window, cx| {
                    paint_piano_roll(&roll_analysis, &roll_hidden, bounds, window, cx);
                },
            )
            .size_full(),
        );

    // Compact scrollable list of detected chords with timestamps
    let chord_rows: AnyElement = if analysis.chords.is_empty() {
        div()
            .text_xs()
            .text_color(muted)
            .child("No distinct chords detected in this audio.")
            .into_any_element()
    } else {
        let mut list = v_flex()
            .id("chord-timeline-list")
            .w_full()
            .max_h(px(220.))
            .overflow_y_scroll()
            .rounded_md()
            .border_1()
            .border_color(border);

        for (ix, chord) in analysis.chords.iter().enumerate() {
            let voicing_names: String = chord
                .midi_notes
                .iter()
                .map(|&m| midi_note_name(m))
                .collect::<Vec<_>>()
                .join(" ");
            list = list.child(
                h_flex()
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .gap_3()
                    .items_center()
                    .when(ix > 0, |row| row.border_t(px(1.)).border_color(border))
                    .child(
                        div()
                            .w(px(58.))
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(muted)
                            .child(format_timestamp(chord.start_s)),
                    )
                    .child(
                        div()
                            .w(px(64.))
                            .flex_shrink_0()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(primary)
                            .child(chord.symbol()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_xs()
                            .text_color(fg)
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(voicing_names),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(muted)
                            .child(format!("{:.1}s", chord.duration_s)),
                    ),
            );
        }
        list.into_any_element()
    };

    // Compact summary of top detected note range
    let notes_summary = if analysis.notes.is_empty() {
        SharedString::new_static("Notes: none detected above threshold")
    } else {
        let min_m = analysis.notes.iter().map(|n| n.midi).min().unwrap_or(60);
        let max_m = analysis.notes.iter().map(|n| n.midi).max().unwrap_or(60);
        let preview: String = analysis
            .notes
            .iter()
            .take(16)
            .map(|n| midi_note_name(n.midi))
            .collect::<Vec<_>>()
            .join(" · ");
        let suffix = if analysis.notes.len() > 16 {
            " …"
        } else {
            ""
        };
        SharedString::from(format!(
            "Note range {}–{} · First notes: {preview}{suffix}",
            midi_note_name(min_m),
            midi_note_name(max_m),
        ))
    };

    v_flex()
        .w_full()
        .gap_3()
        .child(stats_row)
        .children(legend)
        .child(roll)
        .child(div().text_xs().text_color(muted).child(notes_summary))
        .child(chord_rows)
        .into_any_element()
}

fn midi_toggle_row(
    id: &'static str,
    label: &'static str,
    checked: bool,
    fg: gpui::Hsla,
    on_toggle: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> AnyElement {
    h_flex()
        .items_center()
        .gap_2()
        .child(Switch::new(id).checked(checked).on_click(on_toggle))
        .child(div().text_xs().text_color(fg).child(label))
        .into_any_element()
}

fn render_export_controls(entity: Entity<ChordMidiState>, cx: &mut App) -> AnyElement {
    let (include_chords, include_notes, quantize, analysis, excluded, can_export) = {
        let s = entity.read(cx);
        let analysis = match &s.phase {
            Phase::Done(a) => Some(a.clone()),
            _ => None,
        };
        let can_export = analysis
            .as_ref()
            .is_some_and(|a| has_exportable_tracks(a, &s.export_options(a)));
        (
            s.include_chords,
            s.include_notes,
            s.quantize,
            analysis,
            s.export_excluded.clone(),
            can_export,
        )
    };
    let ready = analysis.is_some();
    let instruments: Vec<DetectedInstrumentTrack> = analysis
        .as_ref()
        .map(|a| a.instruments.clone())
        .unwrap_or_default();
    let fg = Colors::foreground(cx);
    let muted = Colors::muted_foreground(cx);

    let e_chords = entity.clone();
    let e_notes = entity.clone();
    let e_quant = entity.clone();
    let e_export = entity.clone();

    let mut general = h_flex()
        .flex_wrap()
        .gap_4()
        .items_center()
        .child(midi_toggle_row(
            "midi-inc-chords",
            "Include Chords track",
            include_chords,
            fg,
            move |&on, _, cx| {
                e_chords.update(cx, |s, cx| {
                    s.include_chords = on;
                    cx.notify();
                });
            },
        ));
    if instruments.is_empty() {
        general = general.child(midi_toggle_row(
            "midi-inc-notes",
            "Include Notes / Melody track",
            include_notes,
            fg,
            move |&on, _, cx| {
                e_notes.update(cx, |s, cx| {
                    s.include_notes = on;
                    cx.notify();
                });
            },
        ));
    }
    general = general.child(midi_toggle_row(
        "midi-quantize",
        "Quantize to 1/16th grid",
        quantize,
        fg,
        move |&on, _, cx| {
            e_quant.update(cx, |s, cx| {
                s.quantize = on;
                cx.notify();
            });
        },
    ));

    // One switch per detected instrument: each becomes its own track & channel.
    let instrument_toggles = (!instruments.is_empty()).then(|| {
        let mut grid = h_flex().flex_wrap().gap_x_4().gap_y_2().items_center();
        for track in &instruments {
            let class = track.class;
            let e = entity.clone();
            grid = grid.child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Switch::new(("midi-inc-instrument", track.midi_channel as usize))
                            .checked(!excluded.contains(&class))
                            .on_click(move |&on, _, cx| {
                                e.update(cx, |s, cx| {
                                    if on {
                                        s.export_excluded.remove(&class);
                                    } else {
                                        s.export_excluded.insert(class);
                                    }
                                    cx.notify();
                                });
                            }),
                    )
                    .child(div().size(px(9.)).rounded_sm().bg(instrument_color(class)))
                    .child(div().text_xs().text_color(fg).child(class.label()))
                    .child(div().text_xs().text_color(muted).child(format!(
                        "Ch {} · {}",
                        track.midi_channel + 1,
                        track.notes.len()
                    ))),
            );
        }
        v_flex()
            .w_full()
            .gap_1p5()
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child("Instrument tracks (each on its own MIDI channel; drums on Ch 10):"),
            )
            .child(grid)
    });

    v_flex()
        .w_full()
        .gap_3()
        .child(general)
        .children(instrument_toggles)
        .child(
            h_flex()
                .gap_3()
                .items_center()
                .child(
                    Button::new("chord-export-midi")
                        .primary()
                        .small()
                        .disabled(!can_export)
                        .label("Export MIDI (.mid)…")
                        .on_click(move |_, window, cx| {
                            ChordMidiState::export_midi(e_export.clone(), window, cx);
                        }),
                )
                .when(!ready, |row| {
                    row.child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("Run analysis first to enable MIDI export."),
                    )
                }),
        )
        .into_any_element()
}

/// Pitch range shown in the roll: the fixed analyzer range in Fast Mode, else the
/// range of the visible pitched notes (at least two octaves).
fn roll_pitch_range(analysis: &HarmonyAnalysis, hidden: &HashSet<InstrumentClass>) -> (u8, u8) {
    if analysis.instruments.is_empty() {
        return (MIN_MIDI_NOTE, MAX_MIDI_NOTE);
    }
    let (lo, hi) = analysis
        .instruments
        .iter()
        .filter(|t| !t.is_drum && !hidden.contains(&t.class))
        .flat_map(|t| t.notes.iter().map(|n| n.midi))
        .fold((u8::MAX, 0u8), |(lo, hi), m| (lo.min(m), hi.max(m)));
    if lo > hi {
        return (MIN_MIDI_NOTE, MAX_MIDI_NOTE);
    }
    let (mut lo, mut hi) = (lo.saturating_sub(2), hi.saturating_add(2).min(127));
    while hi - lo < 24 {
        lo = lo.saturating_sub(1);
        hi = (hi + 1).min(127);
    }
    (lo, hi)
}

fn paint_piano_roll(
    analysis: &HarmonyAnalysis,
    hidden: &HashSet<InstrumentClass>,
    bounds: Bounds<gpui::Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    if w < 16. || h < 16. || analysis.duration_s <= 0.01 {
        return;
    }
    let origin = bounds.origin;
    let primary = Colors::primary(cx);
    let fg = Colors::foreground(cx);
    let border = Colors::border(cx);

    let header_h = 24.0_f32;
    let has_drums = analysis
        .instruments
        .iter()
        .any(|t| t.is_drum && !t.notes.is_empty() && !hidden.contains(&t.class));
    let drum_lane_h = if has_drums { 12.0_f32 } else { 0.0 };
    let roll_top = header_h + 2.0;
    let roll_h = (h - roll_top - 4.0 - drum_lane_h).max(8.0);
    let dur = analysis.duration_s.max(0.1);

    let (min_note, max_note) = roll_pitch_range(analysis, hidden);
    let pitch_span = f32::from((max_note - min_note).max(1));

    // Subtle octave grid lines (every C) inside the note roll.
    for octave_midi in (0u8..=120).step_by(12) {
        if octave_midi <= min_note || octave_midi >= max_note {
            continue;
        }
        let norm = f32::from(octave_midi - min_note) / pitch_span;
        let y = roll_top + (1.0 - norm) * roll_h;
        window.paint_quad(fill(
            Bounds::new(point(origin.x, origin.y + px(y)), size(px(w), px(1.))),
            border.opacity(0.45),
        ));
    }

    // Header separator
    window.paint_quad(fill(
        Bounds::new(
            point(origin.x, origin.y + px(header_h)),
            size(px(w), px(1.)),
        ),
        border,
    ));

    // Chord spans along the top strip (with subtle alternating blocks & labels).
    let font = window.text_style().font();
    for (ix, chord) in analysis.chords.iter().enumerate() {
        let x0 = (chord.start_s / dur).clamp(0.0, 1.0) * w;
        let x1 = ((chord.start_s + chord.duration_s) / dur).clamp(0.0, 1.0) * w;
        let cw = (x1 - x0).max(1.5);
        let bg = if ix % 2 == 0 {
            primary.opacity(0.18)
        } else {
            primary.opacity(0.09)
        };
        window.paint_quad(fill(
            Bounds::new(
                point(origin.x + px(x0), origin.y + px(1.)),
                size(px(cw), px(header_h - 2.)),
            ),
            bg,
        ));
        // Subtle vertical chord boundary line down through the piano roll
        if x0 > 1.0 {
            window.paint_quad(fill(
                Bounds::new(
                    point(origin.x + px(x0), origin.y + px(1.)),
                    size(px(1.), px(h - 2.)),
                ),
                border.opacity(0.55),
            ));
        }
        if cw >= 24.0 {
            let label: SharedString = chord.symbol().into();
            let run = gpui::TextRun {
                len: label.len(),
                font: font.clone(),
                color: fg,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let shaped = window
                .text_system()
                .shape_line(label, px(10.5), &[run], None);
            if f32::from(shaped.width()) + 6.0 <= cw {
                let _ = shaped.paint(
                    point(origin.x + px(x0 + 4.), origin.y + px(5.)),
                    px(14.),
                    gpui::TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
        }
    }

    let note_h = (roll_h / pitch_span * 1.45).clamp(2.0, 6.0);
    let mut paint_note =
        |midi: u8, start_s: f32, duration_s: f32, velocity: u8, color: gpui::Hsla| {
            let x0 = (start_s / dur).clamp(0.0, 1.0) * w;
            let x1 = ((start_s + duration_s) / dur).clamp(0.0, 1.0) * w;
            let nw = (x1 - x0).max(2.0);
            let norm = f32::from(midi.clamp(min_note, max_note) - min_note) / pitch_span;
            let y = roll_top + (1.0 - norm) * (roll_h - note_h);
            let alpha = (0.45 + 0.52 * (f32::from(velocity) / 127.0)).clamp(0.4, 0.98);
            window.paint_quad(
                fill(
                    Bounds::new(
                        point(origin.x + px(x0), origin.y + px(y)),
                        size(px(nw), px(note_h)),
                    ),
                    color.opacity(alpha),
                )
                .corner_radii(px(1.5)),
            );
        };

    if analysis.instruments.is_empty() {
        // Fast Mode: one colour for every detected note.
        for note in &analysis.notes {
            paint_note(
                note.midi,
                note.start_s,
                note.duration_s,
                note.velocity,
                primary,
            );
        }
        return;
    }

    // Multi-instrument: each instrument in its own colour, drawn in channel order.
    for track in analysis
        .instruments
        .iter()
        .filter(|t| !t.is_drum && !hidden.contains(&t.class))
    {
        let color = instrument_color(track.class);
        for note in &track.notes {
            paint_note(
                note.midi,
                note.start_s,
                note.duration_s,
                note.velocity,
                color,
            );
        }
    }

    // Drum hits as ticks in a lane along the bottom.
    if has_drums {
        let lane_y = h - drum_lane_h - 2.0;
        window.paint_quad(fill(
            Bounds::new(
                point(origin.x, origin.y + px(lane_y - 1.0)),
                size(px(w), px(1.)),
            ),
            border.opacity(0.6),
        ));
        for track in analysis
            .instruments
            .iter()
            .filter(|t| t.is_drum && !hidden.contains(&t.class))
        {
            let color = instrument_color(track.class);
            for note in &track.notes {
                let x = (note.start_s / dur).clamp(0.0, 1.0) * w;
                window.paint_quad(fill(
                    Bounds::new(
                        point(origin.x + px(x), origin.y + px(lane_y + 1.0)),
                        size(px(1.5), px(drum_lane_h - 2.0)),
                    ),
                    color.opacity(0.7),
                ));
            }
        }
    }
}
