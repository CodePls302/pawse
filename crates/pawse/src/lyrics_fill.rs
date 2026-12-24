pub use app_core::lyric_rows::{
    ACTIVE_TOLERANCE_MS, BackingRow, INTERLUDE_MIN_MS, INTERLUDE_TEXT, LyricRow, RowKind,
    active_row, build_rows, fill_span, format_ms, progress, row_end, sung_until, word_end,
};
use gpui::prelude::FluentBuilder;
use gpui::{
    Bounds, Div, FontStyle, FontWeight, Hsla, ParentElement, Pixels, SharedString, Styled, Window,
    div, px,
};

const EDGE_FADE_ABOVE: f32 = 0.12;
const EDGE_FADE_BELOW: f32 = 0.3;
const FEATHER_PX: f32 = 12.;
const FEATHER_ALPHA: [f32; 4] = [0.85, 0.6, 0.35, 0.12];
const FILL_BLEED: f32 = 0.25;
const BLEED_SNAP_PX: f32 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineFont {
    pub size: Pixels,
    pub weight: FontWeight,
    pub style: FontStyle,
}

#[derive(Debug, PartialEq)]
pub struct LineShape {
    pub rows: Vec<Pixels>,
    pub total: Pixels,
    pub words: Vec<WordSpan>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WordSpan {
    pub start_ms: u32,
    pub end_ms: u32,
    pub left: Pixels,
    pub right: Pixels,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WordFill {
    pub filled: Pixels,
    pub wake_ms: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FillRect {
    pub row: usize,
    pub left: Pixels,
    pub right: Pixels,
    pub alpha: f32,
}

pub struct FillPlan {
    pub t: f32,
    pub width: Pixels,
    pub pitch: Pixels,
    pub edge_row: usize,
    pub edge_x: Pixels,
    pub rows: Vec<Pixels>,
}

#[derive(Clone, Copy)]
pub struct EdgeFade {
    top: Pixels,
    bottom: Pixels,
    reach_above: Pixels,
    reach_below: Pixels,
    above: f32,
    below: f32,
}

impl EdgeFade {
    pub fn new(
        viewport: Bounds<Pixels>,
        hidden_above: Pixels,
        hidden_below: Pixels,
    ) -> Option<Self> {
        let reach_above = viewport.size.height * EDGE_FADE_ABOVE;
        let reach_below = Self::tail(viewport.size.height);
        (reach_above > px(0.)).then(|| Self {
            top: viewport.top(),
            bottom: viewport.bottom(),
            reach_above,
            reach_below,
            above: (hidden_above / reach_above).clamp(0., 1.),
            below: (hidden_below / reach_below).clamp(0., 1.),
        })
    }

    pub fn tail(viewport_height: Pixels) -> Pixels {
        viewport_height * EDGE_FADE_BELOW
    }

    pub fn alpha(&self, top: Pixels, bottom: Pixels) -> f32 {
        let edge = |gap: Pixels, reach: Pixels, strength: f32| {
            let t = (gap / reach).clamp(0., 1.);
            1. - strength * (1. - t * t * (3. - 2. * t))
        };
        edge(top - self.top, self.reach_above, self.above)
            * edge(self.bottom - bottom, self.reach_below, self.below)
    }
}

pub fn word_spans(
    words: &[lyrics::Word],
    line_end_ms: Option<u32>,
    x_for: impl Fn(usize) -> Pixels,
) -> Vec<WordSpan> {
    let mut spans: Vec<WordSpan> = Vec::with_capacity(words.len());
    for word in words {
        let end_ms = word_end(words, word, line_end_ms);
        let left = spans.last().map_or(px(0.), |prev| prev.right);
        spans.push(WordSpan {
            start_ms: word.start_ms,
            end_ms,
            left,
            right: x_for(word.range.end).max(left),
        });
    }
    spans
}

pub fn word_fill(spans: &[WordSpan], total: Pixels, now_ms: u64) -> WordFill {
    let mut filled = px(0.);
    let mut wake_ms: Option<f32> = None;
    let mut done = true;
    for span in spans {
        let (start, end) = (span.start_ms as u64, span.end_ms as u64);
        if now_ms >= end {
            filled = filled.max(span.right);
            continue;
        }
        done = false;
        let wait = if now_ms >= start {
            let t = (now_ms - start) as f32 / (end - start) as f32;
            filled = filled.max(span.left + (span.right - span.left) * t);
            (end - start) as f32 / f32::from(span.right - span.left).max(1.)
        } else {
            (start - now_ms) as f32
        };
        wake_ms = Some(wake_ms.map_or(wait, |current| current.min(wait)));
    }
    if done {
        return WordFill {
            filled: total,
            wake_ms: None,
        };
    }
    WordFill {
        filled: filled.min(total),
        wake_ms,
    }
}

pub fn shape_line(
    window: &mut Window,
    text: &SharedString,
    width: Pixels,
    font: LineFont,
    words: &[lyrics::Word],
    line_end_ms: Option<u32>,
) -> Option<LineShape> {
    if text.is_empty() || width <= px(0.) {
        return None;
    }

    let mut style = window.text_style();
    style.font_size = font.size.into();
    style.font_weight = font.weight;
    style.font_style = font.style;
    let run = style.to_run(text.len());

    let lines = window
        .text_system()
        .shape_text(text.clone(), font.size, &[run], Some(width), None)
        .ok()?;
    let wrapped = lines.into_iter().next()?;
    let layout = wrapped.unwrapped_layout.clone();

    let mut starts: Vec<usize> = Vec::with_capacity(wrapped.wrap_boundaries.len() + 1);
    starts.push(0);
    for boundary in wrapped.wrap_boundaries.iter() {
        let run = layout.runs.get(boundary.run_ix)?;
        let glyph = run.glyphs.get(boundary.glyph_ix)?;
        starts.push(glyph.index);
    }

    let mut rows = Vec::with_capacity(starts.len());
    for (ix, start) in starts.iter().enumerate() {
        let start_x = layout.x_for_index(*start);
        let end_x = match starts.get(ix + 1) {
            Some(next) => layout.x_for_index(*next),
            None => layout.width,
        };
        rows.push((end_x - start_x).max(px(0.)));
    }

    let total = rows.iter().fold(px(0.), |acc, w| acc + *w);
    if total <= px(0.) {
        return None;
    }

    let origin = layout.x_for_index(0);
    let words = word_spans(words, line_end_ms, |index| {
        (layout.x_for_index(index) - origin).clamp(px(0.), total)
    });

    Some(LineShape { rows, total, words })
}

pub fn fill_plan(shape: &LineShape, width: Pixels, pitch: Pixels, t: f32) -> FillPlan {
    fill_plan_at(shape, width, pitch, shape.total * t.clamp(0., 1.))
}

pub fn fill_plan_at(shape: &LineShape, width: Pixels, pitch: Pixels, filled: Pixels) -> FillPlan {
    let filled = filled.clamp(px(0.), shape.total);
    let t = if shape.total > px(0.) {
        f32::from(filled) / f32::from(shape.total)
    } else {
        1.
    };
    let mut remaining = filled;
    let last = shape.rows.len().saturating_sub(1);
    let mut edge_row = last;
    let mut edge_x = shape.rows.get(last).copied().unwrap_or(px(0.));

    for (ix, row_width) in shape.rows.iter().enumerate() {
        if remaining <= *row_width || ix == last {
            edge_row = ix;
            edge_x = if remaining > *row_width {
                *row_width
            } else {
                remaining
            };
            break;
        }
        remaining -= *row_width;
    }

    FillPlan {
        t,
        width,
        pitch,
        edge_row,
        edge_x,
        rows: shape.rows.clone(),
    }
}

pub fn feather_span(end: Pixels, row_width: Pixels) -> (Pixels, Pixels) {
    let feather = px(FEATHER_PX).min(end).min((row_width - end).max(px(0.)));
    ((end - feather / 2.).max(px(0.)), feather)
}

pub fn fill_rects(plan: &FillPlan) -> Vec<FillRect> {
    let mut out: Vec<FillRect> = Vec::new();
    if plan.rows.is_empty() {
        return out;
    }

    for row in 0..=plan.edge_row.min(plan.rows.len() - 1) {
        let row_width = plan.rows[row];

        if row != plan.edge_row {
            if row_width > px(0.) {
                out.push(FillRect {
                    row,
                    left: px(0.),
                    right: row_width,
                    alpha: 1.,
                });
            }
            continue;
        }

        let (solid_end, feather) = feather_span(plan.edge_x, row_width);

        if solid_end > px(0.) {
            out.push(FillRect {
                row,
                left: px(0.),
                right: solid_end,
                alpha: 1.,
            });
        }

        if feather <= px(0.) {
            continue;
        }

        let band = feather / FEATHER_ALPHA.len() as f32;
        for (step, alpha) in FEATHER_ALPHA.iter().enumerate() {
            let left = solid_end + band * step as f32;
            out.push(FillRect {
                row,
                left,
                right: left + band,
                alpha: *alpha,
            });
        }
    }

    out
}

pub fn fill_children(
    plan: &FillPlan,
    text: &SharedString,
    font: LineFont,
    color: Hsla,
) -> Vec<Div> {
    fill_rects(plan)
        .into_iter()
        .map(|rect| layer(plan, rect, text, font, color))
        .collect()
}

fn layer(plan: &FillPlan, rect: FillRect, text: &SharedString, font: LineFont, color: Hsla) -> Div {
    let top = plan.pitch * rect.row as f32;
    let bleed = font.size * FILL_BLEED;
    let row_width = plan.rows.get(rect.row).copied().unwrap_or(rect.right);
    let left = if rect.left <= px(BLEED_SNAP_PX) {
        rect.left - bleed
    } else {
        rect.left
    };
    let right = if rect.right >= row_width - px(BLEED_SNAP_PX) {
        rect.right + bleed
    } else {
        rect.right
    };
    div()
        .absolute()
        .left(left)
        .top(top)
        .w(right - left)
        .h(plan.pitch)
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .left(-left)
                .top(-top)
                .w(plan.width)
                .text_size(font.size)
                .font_weight(font.weight)
                .when(font.style == FontStyle::Italic, |d| d.italic())
                .text_color(color.opacity(rect.alpha))
                .child(text.clone()),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use app_core::lyric_rows::OPEN_WORD_MS;

    fn timed(start_ms: u32, end_ms: Option<u32>, range: std::ops::Range<usize>) -> lyrics::Word {
        lyrics::Word {
            range,
            start_ms,
            end_ms,
        }
    }

    fn viewport() -> Bounds<Pixels> {
        Bounds::new(
            gpui::point(px(0.), px(100.)),
            gpui::size(px(300.), px(500.)),
        )
    }

    #[test]
    fn edge_rows_fade_only_where_text_is_hidden_past_the_edge() {
        let fade = EdgeFade::new(viewport(), px(200.), px(200.)).unwrap();
        assert_eq!(fade.alpha(px(100.), px(140.)), 0.);
        assert_eq!(fade.alpha(px(560.), px(600.)), 0.);
        assert_eq!(fade.alpha(px(300.), px(340.)), 1.);
        let near = fade.alpha(px(130.), px(170.));
        assert!(near > 0. && near < 1.);

        let at_start = EdgeFade::new(viewport(), px(0.), px(200.)).unwrap();
        assert_eq!(at_start.alpha(px(108.), px(148.)), 1.);
        assert_eq!(at_start.alpha(px(560.), px(600.)), 0.);

        let barely = EdgeFade::new(viewport(), px(9.), px(0.)).unwrap();
        assert!(barely.alpha(px(100.), px(140.)) > 0.8);
        assert_eq!(barely.alpha(px(560.), px(600.)), 1.);
    }

    #[test]
    fn the_bottom_edge_fades_farther_than_the_top() {
        let fade = EdgeFade::new(viewport(), px(200.), px(200.)).unwrap();
        assert_eq!(fade.alpha(px(200.), px(240.)), 1.);
        assert!(fade.alpha(px(460.), px(500.)) < 1.);
    }

    #[test]
    fn an_empty_viewport_has_no_fade() {
        let flat = Bounds::new(gpui::point(px(0.), px(0.)), gpui::size(px(300.), px(0.)));
        assert!(EdgeFade::new(flat, px(10.), px(10.)).is_none());
    }

    #[test]
    fn a_zero_width_wrapped_row_draws_nothing() {
        let rects = fill_rects(&plan_of(vec![px(0.), px(60.)], 0.5));
        assert!(rects.iter().all(|r| r.row == 1));
        assert!(rects.iter().all(|r| r.right > r.left));

        let plan = plan_of(vec![px(0.), px(60.)], 1.);
        assert_eq!(plan.edge_row, 1);
        assert_eq!(plan.edge_x, px(60.));
    }

    #[test]
    fn a_single_row_shape_fills_straight_across() {
        assert!(fill_rects(&plan_of(vec![px(80.)], 0.)).is_empty());

        let rects = fill_rects(&plan_of(vec![px(80.)], 0.5));
        assert!(rects.iter().all(|r| r.row == 0));
        assert_eq!(rects[0].left, px(0.));
        assert_eq!(rects[0].right, px(40. - FEATHER_PX / 2.));
        assert_eq!(rects.last().unwrap().right, px(40. + FEATHER_PX / 2.));

        assert_eq!(
            fill_rects(&plan_of(vec![px(80.)], 1.)),
            vec![FillRect {
                row: 0,
                left: px(0.),
                right: px(80.),
                alpha: 1.,
            }]
        );
    }

    fn plan_of(rows: Vec<Pixels>, t: f32) -> FillPlan {
        let total = rows.iter().fold(px(0.), |acc, w| acc + *w);
        fill_plan(
            &LineShape {
                rows,
                total,
                words: Vec::new(),
            },
            px(300.),
            px(20.),
            t,
        )
    }

    #[test]
    fn an_untouched_line_draws_nothing() {
        assert!(fill_rects(&plan_of(vec![px(100.), px(60.)], 0.)).is_empty());
    }

    #[test]
    fn an_empty_shape_draws_nothing() {
        assert!(fill_rects(&plan_of(Vec::new(), 1.)).is_empty());
    }

    #[test]
    fn a_finished_line_is_one_solid_rect_per_row() {
        let rects = fill_rects(&plan_of(vec![px(100.), px(60.)], 1.));
        assert_eq!(
            rects,
            vec![
                FillRect {
                    row: 0,
                    left: px(0.),
                    right: px(100.),
                    alpha: 1.
                },
                FillRect {
                    row: 1,
                    left: px(0.),
                    right: px(60.),
                    alpha: 1.
                },
            ]
        );
    }

    #[test]
    fn the_ramp_sits_astride_the_edge_and_stays_inside_the_row() {
        let rects = fill_rects(&plan_of(vec![px(100.), px(60.)], 0.75));
        assert_eq!(
            rects.first().map(|r| (r.row, r.right, r.alpha)),
            Some((0, px(100.), 1.))
        );

        let ramp: Vec<&FillRect> = rects.iter().filter(|r| r.row == 1).collect();
        assert_eq!(ramp.len(), FEATHER_ALPHA.len() + 1);
        assert_eq!(ramp[0].left, px(0.));
        assert_eq!(ramp[0].right, px(20. - FEATHER_PX / 2.));
        assert_eq!(ramp[0].alpha, 1.);
        assert_eq!(ramp.last().unwrap().right, px(20. + FEATHER_PX / 2.));

        for pair in ramp.windows(2) {
            assert_eq!(pair[0].right, pair[1].left);
            assert!(pair[0].alpha > pair[1].alpha);
        }
        let widths = [px(100.), px(60.)];
        for rect in &rects {
            assert!(rect.left >= px(0.));
            assert!(rect.right <= widths[rect.row]);
            assert!(rect.right >= rect.left);
        }
    }

    #[test]
    fn rows_behind_the_edge_are_solid_across_their_own_width() {
        let rects = fill_rects(&plan_of(vec![px(40.), px(90.), px(70.)], 0.8));
        let solid: Vec<(usize, Pixels)> = rects
            .iter()
            .filter(|r| r.alpha == 1.)
            .map(|r| (r.row, r.right))
            .collect();
        assert_eq!(solid[0], (0, px(40.)));
        assert_eq!(solid[1], (1, px(90.)));
        assert_eq!(solid[2].0, 2);
        assert!(solid[2].1 < px(70.));
        assert!(
            rects
                .iter()
                .all(|r| r.right <= [px(40.), px(90.), px(70.)][r.row])
        );
    }

    #[test]
    fn a_row_boundary_keeps_the_earlier_row_full() {
        let plan = plan_of(vec![px(100.), px(60.)], 100. / 160.);
        assert_eq!(plan.edge_row, 0);
        assert_eq!(plan.edge_x, px(100.));
    }

    #[test]
    fn feather_is_centred_on_the_edge() {
        let (solid_end, feather) = feather_span(px(120.), px(300.));
        assert_eq!(feather, px(FEATHER_PX));
        assert_eq!(solid_end, px(120. - FEATHER_PX / 2.));
        assert_eq!(solid_end + feather, px(120. + FEATHER_PX / 2.));
    }

    #[test]
    fn feather_collapses_at_the_row_ends() {
        assert_eq!(feather_span(px(0.), px(300.)), (px(0.), px(0.)));
        assert_eq!(feather_span(px(300.), px(300.)), (px(300.), px(0.)));
        let (solid_end, feather) = feather_span(px(4.), px(300.));
        assert_eq!(feather, px(4.));
        assert_eq!(solid_end, px(2.));
        let (solid_end, feather) = feather_span(px(297.), px(300.));
        assert_eq!(feather, px(3.));
        assert_eq!(solid_end + feather, px(298.5));
    }

    #[test]
    fn fill_plan_walks_wrapped_rows() {
        let shape = LineShape {
            rows: vec![px(100.), px(60.)],
            total: px(160.),
            words: Vec::new(),
        };
        let start = fill_plan(&shape, px(100.), px(20.), 0.);
        assert_eq!(start.edge_row, 0);
        assert_eq!(start.edge_x, px(0.));

        let mid = fill_plan(&shape, px(100.), px(20.), 0.75);
        assert_eq!(mid.edge_row, 1);
        assert_eq!(mid.edge_x, px(20.));

        let end = fill_plan(&shape, px(100.), px(20.), 1.);
        assert_eq!(end.edge_row, 1);
        assert_eq!(end.edge_x, px(60.));
    }

    fn ten_px_per_byte(index: usize) -> Pixels {
        px(index as f32 * 10.)
    }

    #[test]
    fn word_spans_sweep_from_the_previous_word_and_borrow_missing_ends() {
        let words = [
            timed(1_000, None, 1..4),
            timed(2_000, Some(2_500), 5..8),
            timed(3_000, None, 9..12),
        ];
        let spans = word_spans(&words, Some(4_000), ten_px_per_byte);
        assert_eq!(
            spans,
            vec![
                WordSpan {
                    start_ms: 1_000,
                    end_ms: 2_000,
                    left: px(0.),
                    right: px(40.)
                },
                WordSpan {
                    start_ms: 2_000,
                    end_ms: 2_500,
                    left: px(40.),
                    right: px(80.)
                },
                WordSpan {
                    start_ms: 3_000,
                    end_ms: 4_000,
                    left: px(80.),
                    right: px(120.)
                },
            ]
        );
        let open = word_spans(&[timed(5_000, None, 0..2)], None, ten_px_per_byte);
        assert_eq!(open[0].end_ms, 5_000 + OPEN_WORD_MS);
        let late = word_spans(&[timed(5_000, None, 0..2)], Some(4_000), ten_px_per_byte);
        assert_eq!(late[0].end_ms, 5_000 + OPEN_WORD_MS);
        let backwards = word_spans(&[timed(9, Some(3), 0..2)], None, ten_px_per_byte);
        assert_eq!(backwards[0].end_ms, 9);
    }

    #[test]
    fn the_fill_moves_inside_a_word_and_holds_between_words() {
        let spans = word_spans(
            &[
                timed(1_000, Some(2_000), 0..10),
                timed(3_000, Some(3_500), 11..15),
            ],
            None,
            ten_px_per_byte,
        );
        let total = px(160.);
        assert_eq!(word_fill(&spans, total, 0).filled, px(0.));
        assert_eq!(word_fill(&spans, total, 0).wake_ms, Some(1_000.));
        let mid = word_fill(&spans, total, 1_500);
        assert_eq!(mid.filled, px(50.));
        assert_eq!(mid.wake_ms, Some(10.));
        let gap = word_fill(&spans, total, 2_400);
        assert_eq!(gap.filled, px(100.));
        assert_eq!(gap.wake_ms, Some(600.));
        assert_eq!(word_fill(&spans, total, 3_250).filled, px(125.));
        assert_eq!(
            word_fill(&spans, total, 3_500),
            WordFill {
                filled: total,
                wake_ms: None
            }
        );
    }

    #[test]
    fn overlapping_singers_never_pull_the_fill_back() {
        let spans = word_spans(
            &[
                timed(2_000, Some(4_000), 0..5),
                timed(1_000, Some(3_000), 6..10),
            ],
            None,
            ten_px_per_byte,
        );
        let fill = word_fill(&spans, px(100.), 2_500);
        assert_eq!(fill.filled, px(87.5));
        assert!(fill.wake_ms.is_some());
        let instant = word_spans(&[timed(1_000, Some(1_000), 0..4)], None, ten_px_per_byte);
        assert_eq!(word_fill(&instant, px(40.), 1_000).filled, px(40.));
    }

    #[test]
    fn a_word_fill_plan_lands_on_the_wrapped_row() {
        let shape = LineShape {
            rows: vec![px(100.), px(60.)],
            total: px(160.),
            words: Vec::new(),
        };
        let plan = fill_plan_at(&shape, px(100.), px(20.), px(130.));
        assert_eq!(plan.edge_row, 1);
        assert_eq!(plan.edge_x, px(30.));
        assert_eq!(plan.t, 130. / 160.);
        assert_eq!(fill_plan_at(&shape, px(100.), px(20.), px(900.)).t, 1.);
    }
}
