//! Parsed lyrics as rows on a screen: interludes, which row is sung now, and how long.

use i18n::SharedString;

pub const ACTIVE_TOLERANCE_MS: u32 = 50;

const FILL_LEAD: f32 = 0.92;

pub const INTERLUDE_MIN_MS: u32 = 3_000;

pub const INTERLUDE_TEXT: &str = "♪ ♪ ♪";

pub const OPEN_WORD_MS: u32 = 600;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    Lyric,
    Interlude,
}

#[derive(Debug, PartialEq)]
pub struct LyricRow {
    pub text: SharedString,
    pub words: Vec<lyrics::Word>,
    pub background: Option<BackingRow>,
    pub time_ms: Option<u32>,
    pub label: Option<SharedString>,
    pub kind: RowKind,
}

#[derive(Debug, PartialEq)]
pub struct BackingRow {
    pub text: SharedString,
    pub words: Vec<lyrics::Word>,
}

pub fn format_ms(ms: u32) -> SharedString {
    let total_secs = ms / 1000;
    SharedString::from(format!("{:02}:{:02}", total_secs / 60, total_secs % 60))
}

pub fn build_rows(parsed: &lyrics::Lyrics, track_duration_ms: Option<u64>) -> Vec<LyricRow> {
    let base: Vec<LyricRow> = parsed
        .lines
        .iter()
        .map(|l| LyricRow {
            text: SharedString::from(l.text.clone()),
            words: l.words.clone(),
            background: l.background.as_ref().map(|backing| BackingRow {
                text: SharedString::from(backing.text.clone()),
                words: backing.words.clone(),
            }),
            time_ms: l.time_ms,
            label: l.time_ms.map(format_ms),
            kind: RowKind::Lyric,
        })
        .collect();

    if !parsed.synced || base.is_empty() {
        return base;
    }

    let track_end = track_duration_ms.map(|ms| ms.min(u32::MAX as u64) as u32);
    let nexts: Vec<Option<u32>> = (0..base.len())
        .map(|i| base.get(i + 1).and_then(|r| r.time_ms).or(track_end))
        .collect();
    let mut out: Vec<LyricRow> = Vec::with_capacity(base.len() + 1);
    if base[0].time_ms.is_some_and(|ms| ms >= INTERLUDE_MIN_MS) {
        out.push(LyricRow {
            text: SharedString::new_static(INTERLUDE_TEXT),
            words: Vec::new(),
            background: None,
            time_ms: Some(0),
            label: Some(format_ms(0)),
            kind: RowKind::Interlude,
        });
    }
    for (ix, mut row) in base.into_iter().enumerate() {
        let gap = nexts[ix].map(|next| next.saturating_sub(row.time_ms.unwrap_or(0)));

        if row.text.is_empty() {
            if gap.is_some_and(|g| g >= INTERLUDE_MIN_MS) {
                if out
                    .last()
                    .is_some_and(|prev| prev.kind == RowKind::Interlude)
                {
                    continue;
                }
                row.text = SharedString::new_static(INTERLUDE_TEXT);
                row.kind = RowKind::Interlude;
            }
            out.push(row);
            continue;
        }

        out.push(row);
    }

    out
}

pub fn fill_span(
    rows: &[LyricRow],
    ix: usize,
    track_duration_ms: Option<u64>,
) -> Option<(u32, u32)> {
    let row = rows.get(ix)?;
    let start = row.time_ms?;
    let end = row_end(rows, ix, track_duration_ms)?;
    let span = end.saturating_sub(start);
    if span == 0 {
        return None;
    }
    let span = match row.kind {
        RowKind::Interlude => span,
        RowKind::Lyric => ((span as f32 * FILL_LEAD) as u32).max(1),
    };
    Some((start, span))
}

pub fn row_end(rows: &[LyricRow], ix: usize, track_duration_ms: Option<u64>) -> Option<u32> {
    rows.get(ix + 1)
        .and_then(|r| r.time_ms)
        .or_else(|| track_duration_ms.map(|ms| ms.min(u32::MAX as u64) as u32))
}

pub fn sung_until(row: &LyricRow, line_end_ms: Option<u32>) -> Option<u32> {
    let backing = row
        .background
        .as_ref()
        .map_or(&[][..], |backing| &backing.words);
    [&row.words[..], backing]
        .into_iter()
        .flat_map(|words| {
            words
                .iter()
                .map(move |word| word_end(words, word, line_end_ms))
        })
        .max()
}

pub fn word_end(words: &[lyrics::Word], word: &lyrics::Word, line_end_ms: Option<u32>) -> u32 {
    let next_start = words
        .iter()
        .map(|other| other.start_ms)
        .filter(|start| *start > word.start_ms)
        .min();
    word.end_ms
        .or(next_start)
        .or(line_end_ms.filter(|end| *end > word.start_ms))
        .unwrap_or(word.start_ms.saturating_add(OPEN_WORD_MS))
        .max(word.start_ms)
}

pub fn active_row(rows: &[LyricRow], pos_ms: u64) -> Option<usize> {
    if rows.is_empty() {
        return None;
    }
    let pos_ms = (pos_ms + ACTIVE_TOLERANCE_MS as u64).min(u32::MAX as u64) as u32;
    let mut found: Option<usize> = None;
    let mut lo = 0usize;
    let mut hi = rows.len();
    while lo < hi {
        let mid = (lo + hi) / 2;
        match rows[mid].time_ms {
            Some(t) if t <= pos_ms => {
                found = Some(mid);
                lo = mid + 1;
            }
            _ => hi = mid,
        }
    }
    found
}

pub fn progress(now_ms: u64, start_ms: u32, span_ms: u32) -> f32 {
    if span_ms == 0 {
        return 1.;
    }
    let elapsed = now_ms.saturating_sub(start_ms as u64);
    (elapsed as f32 / span_ms as f32).clamp(0., 1.)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn halo() -> lyrics::Lyrics {
        synced(&[
            (
                188_260,
                "How you're plannin' to go about makin' your amends",
            ),
            (194_830, ""),
            (196_980, "To the dead"),
            (201_660, ""),
            (204_460, "To the dead"),
            (209_170, ""),
            (212_850, "With your halo slippin' down"),
        ])
    }

    fn synced_rows_of(lines: &[(u32, &str)]) -> Vec<LyricRow> {
        build_rows(&synced(lines), None)
    }

    fn synced(lines: &[(u32, &str)]) -> lyrics::Lyrics {
        lyrics::Lyrics {
            synced: true,
            lines: lines
                .iter()
                .map(|(ms, text)| lyrics::LyricLine {
                    time_ms: Some(*ms),
                    text: (*text).to_string(),
                    ..Default::default()
                })
                .collect(),
        }
    }

    #[test]
    fn between_lines_only_blank_lines_become_interludes() {
        let rows = build_rows(&halo(), Some(240_000));
        let kinds: Vec<RowKind> = rows.iter().map(|r| r.kind).collect();
        assert_eq!(
            kinds,
            vec![
                RowKind::Interlude,
                RowKind::Lyric,
                RowKind::Lyric,
                RowKind::Lyric,
                RowKind::Lyric,
                RowKind::Lyric,
                RowKind::Interlude,
                RowKind::Lyric,
            ]
        );
        assert_eq!(rows[6].time_ms, Some(209_170));
        assert_eq!(rows[6].text.as_ref(), INTERLUDE_TEXT);
        assert_eq!(rows.len(), 8);
    }

    #[test]
    fn a_late_first_line_gets_an_intro_interlude() {
        let rows = build_rows(&synced(&[(5_000, "one"), (9_000, "two")]), None);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].kind, RowKind::Interlude);
        assert_eq!(rows[0].text.as_ref(), INTERLUDE_TEXT);
        assert_eq!(rows[0].label.as_ref().map(|l| l.as_ref()), Some("00:00"));
        assert_eq!(fill_span(&rows, 0, None), Some((0, 5_000)));
        assert_eq!(active_row(&rows, 0), Some(0));
        assert_eq!(active_row(&rows, 5_000), Some(1));
    }

    #[test]
    fn an_early_first_line_gets_no_intro() {
        let rows = build_rows(&synced(&[(INTERLUDE_MIN_MS - 1, "one")]), None);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, RowKind::Lyric);
    }

    #[test]
    fn a_blank_line_inside_the_intro_folds_into_it() {
        let rows = build_rows(&synced(&[(4_000, ""), (10_000, "one")]), None);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].kind, RowKind::Interlude);
        assert_eq!(fill_span(&rows, 0, None), Some((0, 10_000)));
        assert_eq!(rows[1].text.as_ref(), "one");
    }

    #[test]
    fn a_long_gap_without_a_blank_line_is_left_alone() {
        let rows = build_rows(&synced(&[(0, "one"), (60_000, "two")]), Some(120_000));
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|r| r.kind == RowKind::Lyric));
    }

    #[test]
    fn a_blank_line_needs_at_least_the_minimum() {
        let rows = build_rows(
            &synced(&[
                (0, "one"),
                (1_000, ""),
                (1_000 + INTERLUDE_MIN_MS - 1, "two"),
            ]),
            None,
        );
        assert_eq!(rows[1].kind, RowKind::Lyric);
        assert!(rows[1].text.is_empty());

        let rows = build_rows(
            &synced(&[(0, "one"), (1_000, ""), (1_000 + INTERLUDE_MIN_MS, "two")]),
            None,
        );
        assert_eq!(rows[1].kind, RowKind::Interlude);
    }

    #[test]
    fn back_to_back_blank_lines_collapse_into_one_interlude() {
        let rows = build_rows(
            &synced(&[(0, "one"), (4_000, ""), (8_000, ""), (12_000, "two")]),
            None,
        );
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1].kind, RowKind::Interlude);
        assert_eq!(rows[1].time_ms, Some(4_000));
        assert_eq!(fill_span(&rows, 1, None), Some((4_000, 8_000)));
    }

    #[test]
    fn a_lyric_row_keeps_its_whole_interval_less_the_lead() {
        let rows = build_rows(&halo(), Some(240_000));
        let (start, span) = fill_span(&rows, 1, Some(240_000)).unwrap();
        assert_eq!(start, 188_260);
        assert_eq!(span, (6_570. * 0.92) as u32);

        let (_, long_span) =
            fill_span(&synced_rows_of(&[(0, "one"), (60_000, "two")]), 0, None).unwrap();

        assert_eq!(long_span, (60_000. * 0.92) as u32);
    }

    #[test]
    fn an_interlude_row_keeps_its_interval_untouched() {
        let rows = build_rows(&halo(), Some(240_000));
        assert_eq!(fill_span(&rows, 6, Some(240_000)), Some((209_170, 3_680)));
    }

    #[test]
    fn last_row_span_uses_track_duration() {
        let rows = build_rows(&synced(&[(0, "one")]), Some(4_000));
        assert_eq!(fill_span(&rows, 0, Some(4_000)), Some((0, 3_680)));
        assert_eq!(fill_span(&rows, 0, None), None);
    }

    #[test]
    fn a_span_needs_a_row_and_a_following_time() {
        let rows = build_rows(&synced(&[(0, "one"), (3_000, "two")]), Some(9_000));
        assert_eq!(fill_span(&rows, 9, Some(9_000)), None);
        assert_eq!(fill_span(&rows, 0, Some(9_000)), Some((0, 2_760)));
        assert_eq!(fill_span(&rows, 1, Some(9_000)), Some((3_000, 5_520)));
    }

    #[test]
    fn the_fill_starts_at_zero_and_ends_before_the_hand_over() {
        let rows = build_rows(&synced(&[(1_000, "one"), (3_000, "two")]), None);
        let (start, span) = fill_span(&rows, 0, None).unwrap();
        let lead = ACTIVE_TOLERANCE_MS as u64;

        let goes_active = 1_000 - lead;
        assert_eq!(active_row(&rows, goes_active), Some(0));
        assert_eq!(progress(goes_active + lead, start, span), 0.);

        let finishes = start as u64 + span as u64;
        assert!(progress(finishes - 1, start, span) < 1.);
        assert_eq!(progress(finishes, start, span), 1.);

        let hands_over = 3_000 - lead;
        assert_eq!(active_row(&rows, hands_over - 1), Some(0));
        assert_eq!(active_row(&rows, hands_over), Some(1));
        assert!(finishes < hands_over + lead);
    }

    #[test]
    fn a_trailing_blank_line_becomes_the_last_interlude() {
        let rows = build_rows(&synced(&[(0, "one"), (5_000, "")]), Some(20_000));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].kind, RowKind::Interlude);
        assert_eq!(fill_span(&rows, 1, Some(20_000)), Some((5_000, 15_000)));
    }

    #[test]
    fn a_trailing_blank_past_the_reported_duration_stays_blank() {
        let rows = build_rows(&synced(&[(0, "one"), (30_000, "")]), Some(20_000));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].kind, RowKind::Lyric);
        assert!(rows[1].text.is_empty());
    }

    #[test]
    fn collapsing_blank_lines_leaves_no_timing_hole() {
        let rows = build_rows(
            &synced(&[(0, "a"), (4_000, ""), (8_000, ""), (12_000, "b")]),
            None,
        );
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1].kind, RowKind::Interlude);
        assert_eq!(active_row(&rows, 9_000), Some(1));
        assert_eq!(fill_span(&rows, 1, None), Some((4_000, 8_000)));
    }

    #[test]
    fn timestamps_render_as_minutes_and_seconds() {
        assert_eq!(format_ms(0).as_ref(), "00:00");
        assert_eq!(format_ms(59_999).as_ref(), "00:59");
        assert_eq!(format_ms(61_000).as_ref(), "01:01");
        assert_eq!(format_ms(3_600_000).as_ref(), "60:00");
    }

    #[test]
    fn backing_vocals_ride_along_with_their_row() {
        let mut parsed = synced(&[(0, "Hello"), (2_000, "")]);
        let echo = lyrics::Word {
            start_ms: 500,
            end_ms: None,
            range: 1..5,
        };
        parsed.lines[0].background = Some(lyrics::Backing {
            text: "(echo)".into(),
            words: vec![echo.clone()],
        });
        let rows = build_rows(&parsed, Some(10_000));
        assert_eq!(rows[0].text.as_ref(), "Hello");
        let backing = rows[0].background.as_ref().unwrap();
        assert_eq!(backing.text.as_ref(), "(echo)");
        assert_eq!(backing.words, vec![echo]);
        assert_eq!(rows[1].kind, RowKind::Interlude);
        assert_eq!(rows[1].background, None);
    }

    #[test]
    fn a_lone_lyric_line_stays_one_row() {
        let rows = build_rows(&synced(&[(0, "one")]), Some(60_000));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, RowKind::Lyric);
    }

    #[test]
    fn plain_lyrics_pass_through() {
        let parsed = lyrics::Lyrics {
            synced: false,
            lines: vec![lyrics::LyricLine {
                time_ms: None,
                text: "plain".to_string(),
                ..Default::default()
            }],
        };
        let rows = build_rows(&parsed, Some(10_000));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].time_ms, None);
    }

    #[test]
    fn a_timestamp_past_the_reported_duration_has_no_span() {
        let rows = build_rows(&synced(&[(0, "one"), (100_000, "two")]), Some(50_000));
        assert_eq!(fill_span(&rows, rows.len() - 1, Some(50_000)), None);
    }

    #[test]
    fn progress_is_clamped() {
        assert_eq!(progress(0, 1_000, 2_000), 0.);
        assert_eq!(progress(2_000, 1_000, 2_000), 0.5);
        assert_eq!(progress(9_000, 1_000, 2_000), 1.);
    }

    fn row(time_ms: u32, text: &str) -> LyricRow {
        LyricRow {
            text: SharedString::from(text.to_string()),
            words: Vec::new(),
            background: None,
            time_ms: Some(time_ms),
            label: Some(format_ms(time_ms)),
            kind: RowKind::Lyric,
        }
    }

    #[test]
    fn an_unknown_track_length_leaves_the_last_gap_alone() {
        let rows = build_rows(&synced(&[(0, "one"), (2_000, "")]), None);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].kind, RowKind::Lyric);
    }

    #[test]
    fn two_rows_sharing_a_timestamp_have_no_span() {
        let rows = build_rows(&synced(&[(4_000, "one"), (4_000, "two")]), Some(9_000));
        assert_eq!(fill_span(&rows, 1, Some(9_000)), None);
    }

    #[test]
    fn a_zero_span_reads_as_finished() {
        assert_eq!(progress(0, 0, 0), 1.);
    }

    #[test]
    fn no_row_is_active_before_the_first_timestamp() {
        let rows = vec![row(1_000, "one"), row(5_000, "two")];
        assert_eq!(active_row(&rows, 0), None);
        assert_eq!(active_row(&[], 10_000), None);
    }

    #[test]
    fn a_row_goes_active_a_touch_before_its_timestamp() {
        let rows = vec![row(1_000, "one"), row(5_000, "two")];
        let lead = ACTIVE_TOLERANCE_MS as u64;
        assert_eq!(active_row(&rows, 1_000 - lead), Some(0));
        assert_eq!(active_row(&rows, 1_000 - lead - 1), None);
        assert_eq!(active_row(&rows, 1_000), Some(0));
        assert_eq!(active_row(&rows, 4_000), Some(0));
        assert_eq!(active_row(&rows, 5_000 - lead), Some(1));
        assert_eq!(active_row(&rows, 900_000), Some(1));
    }

    #[test]
    fn untimed_rows_are_never_active() {
        let rows = vec![LyricRow {
            text: SharedString::new_static("plain"),
            words: Vec::new(),
            background: None,
            time_ms: None,
            label: None,
            kind: RowKind::Lyric,
        }];
        assert_eq!(active_row(&rows, 10_000), None);
    }

    fn timed(start_ms: u32, end_ms: Option<u32>, range: std::ops::Range<usize>) -> lyrics::Word {
        lyrics::Word {
            start_ms,
            end_ms,
            range,
        }
    }

    #[test]
    fn a_row_is_sung_until_its_last_main_or_backing_word_ends() {
        let mut line = row(1_000, "one two");
        assert_eq!(sung_until(&line, Some(2_000)), None);
        line.words = vec![timed(1_000, Some(1_500), 0..3), timed(1_600, None, 4..7)];
        assert_eq!(sung_until(&line, Some(2_000)), Some(2_000));
        line.background = Some(BackingRow {
            text: SharedString::new_static("(oh oh)"),
            words: vec![timed(1_200, Some(2_400), 0..3), timed(2_500, None, 4..6)],
        });
        assert_eq!(sung_until(&line, Some(2_000)), Some(2_500 + OPEN_WORD_MS));
    }
}
