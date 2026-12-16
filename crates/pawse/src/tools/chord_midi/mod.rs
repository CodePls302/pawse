//! Chord & Note Detection + Standard MIDI (`.mid`) Export tool page.
//!
//! Accessible from:
//! - Tools screen (`Chords & MIDI` page)
//! - App menu bar (`View` -> `Chord & Note Detector (MIDI)…`)
//! - Track right-click context menu (`Detect Chords & Notes (MIDI)…`)
//! - Cover view & Now Playing right-click menus

pub mod decode;

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, Axis, Bounds, Context, Entity, FontWeight, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Task, Window, canvas, div,
    fill, point, px, size,
};
use gpui_component::notification::Notification;
use gpui_component::{
    Disableable, Sizable, WindowExt,
    button::{Button, ButtonVariants},
    h_flex,
    switch::Switch,
    v_flex,
};
use music_library::Track;
use spectrum::harmony::{HarmonyAnalysis, MAX_MIDI_NOTE, MIN_MIDI_NOTE, midi_note_name};
use spectrum::midi::{MidiExportOptions, encode_smf};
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
    Running { progress_permille: u32 },
    Done(Arc<HarmonyAnalysis>),
    Failed(SharedString),
}

/// Entity state for the Chord & Note Detection + MIDI Export tool.
pub struct ChordMidiState {
    target: Option<AnalysisTarget>,
    phase: Phase,
    include_chords: bool,
    include_notes: bool,
    quantize: bool,
    cancel: Option<Arc<AtomicBool>>,
    _task: Option<Task<()>>,
    _progress_task: Option<Task<()>>,
}

impl Default for ChordMidiState {
    fn default() -> Self {
        Self {
            target: None,
            phase: Phase::Idle,
            include_chords: true,
            include_notes: true,
            quantize: false,
            cancel: None,
            _task: None,
            _progress_task: None,
        }
    }
}

impl ChordMidiState {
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
        self.target = Some(target);
        self.phase = Phase::Running {
            progress_permille: 10,
        };

        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(AtomicU32::new(10));
        self.cancel = Some(cancel.clone());

        let progress_poll = progress.clone();
        let cancel_poll = cancel.clone();
        self._progress_task = Some(cx.spawn(async move |this, cx| {
            while !cancel_poll.load(Ordering::Relaxed) {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                let pct = progress_poll.load(Ordering::Relaxed);
                let keep_going = this
                    .update(cx, |state, cx| match &mut state.phase {
                        Phase::Running { progress_permille } => {
                            if *progress_permille != pct {
                                *progress_permille = pct;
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
                    decode::analyze_local_file(
                        &path,
                        start_offset_ms,
                        duration_ms,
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
            let opts = MidiExportOptions {
                include_chords: state.include_chords,
                include_notes: state.include_notes,
                quantize: state.quantize,
                ..Default::default()
            };
            (analysis.clone(), title, opts)
        };
        if !opts.include_chords && !opts.include_notes {
            window.push_notification(
                Notification::warning(
                    "Enable at least one MIDI track (Chords or Notes) to export.",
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

fn render_source_controls(entity: Entity<ChordMidiState>, cx: &mut App) -> AnyElement {
    let (target, phase) = {
        let s = entity.read(cx);
        (s.target.clone(), s.phase.clone())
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
        Phase::Running { progress_permille } => {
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
                            .child("Decoding audio & detecting chords and notes…")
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
        .child(buttons)
        .children(target_card)
        .children(progress_bar)
        .children(error_banner)
        .into_any_element()
}

fn render_results(entity: Entity<ChordMidiState>, cx: &mut App) -> AnyElement {
    let phase = entity.read(cx).phase.clone();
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
        .child(stat_pill(
            "Duration",
            format_duration_short(analysis.duration_s),
        ));

    // Visual piano-roll + chord timeline canvas
    let roll_analysis = analysis.clone();
    let roll = div()
        .w_full()
        .h(px(148.))
        .rounded_md()
        .bg(surface)
        .border_1()
        .border_color(border)
        .overflow_hidden()
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, (), window, cx| {
                    paint_piano_roll(&roll_analysis, bounds, window, cx);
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
    let (include_chords, include_notes, quantize, ready) = {
        let s = entity.read(cx);
        (
            s.include_chords,
            s.include_notes,
            s.quantize,
            matches!(s.phase, Phase::Done(_)),
        )
    };
    let fg = Colors::foreground(cx);
    let muted = Colors::muted_foreground(cx);

    let e_chords = entity.clone();
    let e_notes = entity.clone();
    let e_quant = entity.clone();
    let e_export = entity.clone();

    v_flex()
        .w_full()
        .gap_3()
        .child(
            h_flex()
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
                ))
                .child(midi_toggle_row(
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
                ))
                .child(midi_toggle_row(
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
                )),
        )
        .child(
            h_flex()
                .gap_3()
                .items_center()
                .child(
                    Button::new("chord-export-midi")
                        .primary()
                        .small()
                        .disabled(!ready || (!include_chords && !include_notes))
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

fn paint_piano_roll(
    analysis: &HarmonyAnalysis,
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
    let roll_top = header_h + 2.0;
    let roll_h = (h - roll_top - 4.0).max(8.0);
    let dur = analysis.duration_s.max(0.1);

    // Subtle octave grid lines inside the note roll.
    let pitch_span = (MAX_MIDI_NOTE - MIN_MIDI_NOTE) as f32;
    for octave_midi in [48u8, 60, 72, 84] {
        let norm = (octave_midi - MIN_MIDI_NOTE) as f32 / pitch_span;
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

    // Detected notes as crisp horizontal piano-roll bars!
    let note_h = (roll_h / pitch_span * 1.45).clamp(2.5, 6.0);
    for note in &analysis.notes {
        let x0 = (note.start_s / dur).clamp(0.0, 1.0) * w;
        let x1 = ((note.start_s + note.duration_s) / dur).clamp(0.0, 1.0) * w;
        let nw = (x1 - x0).max(2.5);
        let norm =
            (note.midi.clamp(MIN_MIDI_NOTE, MAX_MIDI_NOTE) - MIN_MIDI_NOTE) as f32 / pitch_span;
        let y = roll_top + (1.0 - norm) * (roll_h - note_h);
        let alpha = (0.45 + 0.52 * (f32::from(note.velocity) / 127.0)).clamp(0.4, 0.98);
        window.paint_quad(
            fill(
                Bounds::new(
                    point(origin.x + px(x0), origin.y + px(y)),
                    size(px(nw), px(note_h)),
                ),
                primary.opacity(alpha),
            )
            .corner_radii(px(1.5)),
        );
    }
}
