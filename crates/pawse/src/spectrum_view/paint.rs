use gpui::{
    App, Bounds, ContentMask, Font, FontWeight, Hsla, Path, Pixels, Point, ShapedLine,
    SharedString, TextAlign, TextRun, Window, fill, linear_color_stop, linear_gradient, point, px,
    size,
};
use spectrum::{Analyzer, ZONES, position, zone_of};

use crate::cover_mode_view::COVER_RADIUS;
use crate::cover_skin::color::{oklch, to_hsla, to_oklch};
use crate::settings_store::SpectrumStyle;

const COVER_STROKE: f32 = 1.6;
const COVER_LIGHT_LUMA: f32 = 0.5;
const COVER_INK_GAP: f32 = 0.3;
const COVER_INK_DARK_MAX_L: f32 = 0.4;
const COVER_INK_LIGHT_MIN_L: f32 = 0.72;
const FLATNESS: f32 = 0.1;
const MAX_STEPS: usize = 16;
const MITER_MIN: f32 = 0.5;
const SOLID: (Point<f32>, Point<f32>, Point<f32>) = (point(0., 1.), point(0., 1.), point(0., 1.));
const COVER_RANGE: (f32, f32) = (-20., -76.);
const SILHOUETTE_RANGE: (f32, f32) = (-22., -74.);
const SILHOUETTE_POINTS: f32 = 400.;
const ZONES_PLOT: (f32, f32) = (18., 20.);
const ZONES_RANGE: (f32, f32) = (-12., -84.);
const ANALYZER_PLOT: (f32, f32) = (34., 38.);
const LABEL_PAD: f32 = 4.;
const ANALYZER_GUTTER: f32 = 32.;
const ANALYZER_RANGE: (f32, f32) = (-12., -96.);
const MONSTERCAT_RANGE: (f32, f32) = (-14., -70.);
const SOUNDCLOUD_RANGE: (f32, f32) = (-16., -72.);
const GUTTER_RANGE: (f32, f32) = (-14., -68.);
const BRAINDANCE_RANGE: (f32, f32) = (-14., -76.);
const WAVETRAIN_RANGE: (f32, f32) = (-14., -74.);
const BRAINDANCE_RULER: f32 = 16.;
/// Bars cover this band; the outer octaves are mostly empty and would only
/// add dead bars at the edges.
const BAR_BAND: (f32, f32) = (32., 14_000.);
const NOTES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];
const TICKS: [(f32, &str); 8] = [
    (50., "50"),
    (100., "100"),
    (200., "200"),
    (500., "500"),
    (1_000., "1k"),
    (2_000., "2k"),
    (5_000., "5k"),
    (10_000., "10k"),
];

#[derive(Clone, Copy)]
pub struct Palette {
    pub accent: Hsla,
    pub fg: Hsla,
    pub muted: Hsla,
    /// Secondary HUD signal colour (Kiroshi cyan in Night City, emergency crimson in Trauma Team).
    pub signal: Hsla,
    /// Equipment seal / peak-hold yellow.
    pub yellow: Hsla,
    /// Dark ink used when backing yellow markers in light mode.
    pub yellow_ink: Hsla,
    pub is_dark: bool,
    /// Hues spread across the frequency range instead of one accent.
    pub rainbow: bool,
    /// The accent is the theme's own (SoundCloud keeps its orange then).
    pub themed: bool,
}

/// Rainbow colour at `t` (0 = lows, 1 = highs): red through to violet.
pub fn hue(t: f32, alpha: f32) -> Hsla {
    gpui::hsla(
        (0.98 - 0.8 * t.clamp(0., 1.)).rem_euclid(1.),
        0.92,
        0.6,
        alpha,
    )
}

const RAINBOW_BUCKETS: usize = 24;

/// Quads collected into one path per colour bucket (one bucket unless rainbow).
struct Batch {
    paths: Vec<Option<Path<Pixels>>>,
}

impl Batch {
    fn new(rainbow: bool) -> Self {
        Self {
            paths: (0..if rainbow { RAINBOW_BUCKETS } else { 1 })
                .map(|_| None)
                .collect(),
        }
    }

    /// `t` 0..=1 picks the bucket.
    fn slot(&mut self, t: f32) -> &mut Option<Path<Pixels>> {
        let n = self.paths.len();
        let i = ((t.clamp(0., 1.) * n as f32) as usize).min(n - 1);
        &mut self.paths[i]
    }

    fn paint(self, window: &mut Window, color: impl Fn(f32) -> gpui::Background) {
        let n = self.paths.len();
        for (i, path) in self.paths.into_iter().enumerate() {
            if let Some(path) = path {
                let t = if n == 1 {
                    0.
                } else {
                    (i as f32 + 0.5) / n as f32
                };
                window.paint_path(path, color(t));
            }
        }
    }
}

pub struct Frame<'a> {
    pub analyzer: &'a Analyzer,
    pub wavetrain: &'a super::wavetrain::WavetrainHistory,
    /// Moves the top of the scale for the non-measuring styles (bars reach
    /// higher with a positive value).
    pub gain_db: f32,
    pub style: SpectrumStyle,
    pub palette: Palette,
    pub cover_luma: f32,
    pub hovered: bool,
    pub reduce_motion: bool,
    pub sweep_phase: f32,
    pub readout: Option<(usize, &'a SharedString)>,
    pub zone_text: &'a [SharedString],
    pub legend: &'a SharedString,
    pub ui_font: &'a Font,
    pub name_font: &'a Font,
    pub mono_font: &'a Font,
}

#[derive(Clone, Copy)]
struct Plot {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    top_db: f32,
    bottom_db: f32,
    corner: f32,
}

impl Plot {
    fn x(&self, hz: f32) -> f32 {
        self.left + self.width * position(hz)
    }

    fn y(&self, db: f32) -> f32 {
        let t = (self.top_db - db) / (self.top_db - self.bottom_db);
        self.top + t.clamp(0., 1.) * self.height
    }

    fn bottom(&self) -> f32 {
        self.top + self.height
    }

    fn right(&self) -> f32 {
        self.left + self.width
    }

    fn corner_center(&self, x: f32) -> Option<Point<f32>> {
        let r = self.corner;
        let (edge, center_x) = if x - self.left < self.right() - x {
            (x - self.left, self.left + r)
        } else {
            (self.right() - x, self.right() - r)
        };
        (edge < r).then(|| point(center_x, self.bottom() - r))
    }

    fn floor(&self, x: f32) -> f32 {
        let Some(center) = self.corner_center(x) else {
            return self.bottom();
        };
        let r = self.corner;
        let dx = (x - center.x).abs().min(r);
        center.y + (r * r - dx * dx).sqrt()
    }

    fn on_arc(&self, p: Point<f32>) -> bool {
        self.corner_center(p.x).is_some_and(|center| {
            p.y >= center.y && (p.x - center.x).hypot(p.y - center.y) > self.corner - COVER_STROKE
        })
    }

    fn bounds(&self, origin: Point<Pixels>) -> Bounds<Pixels> {
        Bounds::new(
            point(origin.x + px(self.left), origin.y + px(self.top)),
            size(px(self.width), px(self.height)),
        )
    }
}

#[derive(Clone, Copy)]
enum Align {
    Left,
    Center,
    Right,
}

pub fn plot_width(style: SpectrumStyle, width: f32) -> f32 {
    match style {
        SpectrumStyle::Cover => width - COVER_STROKE,
        SpectrumStyle::Analyzer => width - ANALYZER_GUTTER,
        _ => width,
    }
}

pub fn shows_detail(style: SpectrumStyle) -> bool {
    matches!(style, SpectrumStyle::Zones | SpectrumStyle::Analyzer)
}

pub fn uses_peaks(style: SpectrumStyle) -> bool {
    matches!(
        style,
        SpectrumStyle::Zones | SpectrumStyle::Analyzer | SpectrumStyle::Braindance
    )
}

pub fn shows_readout(style: SpectrumStyle) -> bool {
    matches!(
        style,
        SpectrumStyle::Zones | SpectrumStyle::Analyzer | SpectrumStyle::Braindance
    )
}

pub fn hover_index(
    style: SpectrumStyle,
    width: f32,
    height: f32,
    x: f32,
    analyzer: &Analyzer,
) -> Option<usize> {
    let freqs = analyzer.frequencies();
    let count = freqs.len();
    let plot = plot(style, width, height);
    let t = (x - plot.left) / plot.width;
    if count == 0 || !(0. ..=1.).contains(&t) {
        return None;
    }
    if style == SpectrumStyle::Braindance {
        let (lo, hi) = (position(BAR_BAND.0), position(BAR_BAND.1));
        let bars = braindance_bar_count(plot.width);
        let bucket = ((t * bars as f32).floor() as usize).min(bars - 1);
        let levels = analyzer.levels();
        let mut best: Option<(usize, f32)> = None;
        for (ix, (&hz, &db)) in freqs.iter().zip(levels).enumerate() {
            let bt = (position(hz) - lo) / (hi - lo);
            if !(0. ..1.).contains(&bt) {
                continue;
            }
            let b = ((bt * bars as f32) as usize).min(bars - 1);
            if b == bucket && best.is_none_or(|(_, max_db)| db > max_db) {
                best = Some((ix, db));
            }
        }
        if let Some((ix, _)) = best {
            return Some(ix);
        }
        let target_pos = lo + t * (hi - lo);
        return Some(((target_pos * (count - 1) as f32).round() as usize).min(count - 1));
    }
    Some(((t * (count - 1) as f32).round() as usize).min(count - 1))
}

pub fn readout_text(style: SpectrumStyle, hz: f32, db: f32) -> SharedString {
    let level = if db < range(style).1 {
        "—".into()
    } else {
        db_value(db)
    };
    format!(
        "{} · {} · {} dB · {}",
        hz_label(hz),
        note(hz),
        level,
        zone_of(hz).name
    )
    .into()
}

pub fn point_step(style: SpectrumStyle, plot_width: f32) -> f32 {
    match style {
        SpectrumStyle::Cover => 3.,
        SpectrumStyle::Silhouette => (plot_width / SILHOUETTE_POINTS).max(3.),
        _ => 2.,
    }
}

fn range(style: SpectrumStyle) -> (f32, f32) {
    match style {
        SpectrumStyle::Cover => COVER_RANGE,
        SpectrumStyle::Silhouette => SILHOUETTE_RANGE,
        SpectrumStyle::Zones => ZONES_RANGE,
        SpectrumStyle::Analyzer => ANALYZER_RANGE,
        SpectrumStyle::Monstercat => MONSTERCAT_RANGE,
        SpectrumStyle::SoundCloud => SOUNDCLOUD_RANGE,
        SpectrumStyle::Gutter => GUTTER_RANGE,
        SpectrumStyle::Braindance => BRAINDANCE_RANGE,
        SpectrumStyle::Wavetrain3D
        | SpectrumStyle::WavetrainRibbon3D
        | SpectrumStyle::WavetrainMesh3D => WAVETRAIN_RANGE,
    }
}

fn plot(style: SpectrumStyle, width: f32, height: f32) -> Plot {
    let edge = COVER_STROKE / 2.;
    let (left, top, w, h) = match style {
        SpectrumStyle::Cover => (edge, 0., width - edge * 2., height - edge),
        SpectrumStyle::Silhouette => (0., 0., width, height),
        SpectrumStyle::Zones => (
            0.,
            ZONES_PLOT.0,
            width,
            height - ZONES_PLOT.0 - ZONES_PLOT.1,
        ),
        SpectrumStyle::Analyzer => (
            0.,
            ANALYZER_PLOT.0,
            width - ANALYZER_GUTTER,
            height - ANALYZER_PLOT.0 - ANALYZER_PLOT.1,
        ),
        SpectrumStyle::Monstercat
        | SpectrumStyle::SoundCloud
        | SpectrumStyle::Gutter
        | SpectrumStyle::Wavetrain3D
        | SpectrumStyle::WavetrainRibbon3D
        | SpectrumStyle::WavetrainMesh3D => (0., 0., width, height),
        SpectrumStyle::Braindance => (0., 2., width, height - BRAINDANCE_RULER - 2.),
    };
    let (top_db, bottom_db) = range(style);
    Plot {
        left,
        top,
        width: w.max(1.),
        height: h.max(1.),
        top_db,
        bottom_db,
        corner: if style == SpectrumStyle::Cover {
            COVER_RADIUS - edge
        } else {
            0.
        },
    }
}

pub fn draw(frame: &Frame, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let origin = bounds.origin;
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    if width < 2. || height < 2. || frame.analyzer.frequencies().len() < 2 {
        return;
    }
    let mut plot = plot(frame.style, width, height);
    if !shows_detail(frame.style) {
        plot.top_db -= frame.gain_db;
    }
    match frame.style {
        SpectrumStyle::Cover => cover(frame, origin, plot, height, window, cx),
        SpectrumStyle::Silhouette => silhouette(frame, origin, plot, window, cx),
        SpectrumStyle::Zones => zones(frame, origin, plot, window, cx),
        SpectrumStyle::Analyzer => analyzer(frame, origin, plot, height, window, cx),
        SpectrumStyle::Monstercat => monstercat(frame, origin, plot, window),
        SpectrumStyle::SoundCloud => soundcloud(frame, origin, plot, window),
        SpectrumStyle::Gutter => gutter(frame, origin, plot, window),
        SpectrumStyle::Braindance => braindance(frame, origin, plot, height, window, cx),
        SpectrumStyle::Wavetrain3D
        | SpectrumStyle::WavetrainRibbon3D
        | SpectrumStyle::WavetrainMesh3D => {
            super::wavetrain::draw(frame, frame.wavetrain, origin, width, height, window);
        }
    }
}

fn cover(
    frame: &Frame,
    origin: Point<Pixels>,
    plot: Plot,
    height: f32,
    window: &mut Window,
    cx: &mut App,
) {
    let dark = frame.cover_luma > COVER_LIGHT_LUMA;
    let ink = if dark { gpui::black() } else { gpui::white() };
    let (fill_top, fill_bottom, stroke) = if dark {
        (0.2, 0.04, 0.72)
    } else {
        (0.26, 0.06, 0.85)
    };
    curve(
        frame,
        origin,
        plot,
        frame.analyzer.levels(),
        cover_ink(frame.palette.accent, frame.cover_luma),
        Some((fill_top, fill_bottom)),
        Some((COVER_STROKE, stroke)),
        window,
    );
    if frame.hovered {
        dividers(
            origin,
            plot,
            height - 10.,
            height,
            ink.opacity(0.45),
            window,
        );
        zone_names(
            frame,
            origin,
            plot,
            height - 16.,
            ink.opacity(0.75),
            window,
            cx,
        );
    }
}

fn cover_ink(accent: Hsla, luma: f32) -> Hsla {
    let bottom = oklch(luma, luma, luma).l;
    let mut ink = to_oklch(accent);
    ink.l = if luma > COVER_LIGHT_LUMA {
        ink.l.min(COVER_INK_DARK_MAX_L).min(bottom - COVER_INK_GAP)
    } else {
        ink.l.max(COVER_INK_LIGHT_MIN_L).max(bottom + COVER_INK_GAP)
    }
    .clamp(0., 1.);
    to_hsla(ink, accent.a)
}

fn silhouette(frame: &Frame, origin: Point<Pixels>, plot: Plot, window: &mut Window, cx: &mut App) {
    let palette = frame.palette;
    curve(
        frame,
        origin,
        plot,
        frame.analyzer.levels(),
        palette.accent,
        Some((0.32, 0.03)),
        Some((1.6, 1.)),
        window,
    );
    rect(
        origin,
        plot.left,
        plot.bottom() - 1.,
        plot.width,
        1.,
        palette.fg.opacity(0.14),
        window,
    );
    if frame.hovered {
        dividers(
            origin,
            plot,
            plot.bottom() - 10.,
            plot.bottom(),
            palette.fg.opacity(0.45),
            window,
        );
        zone_names(
            frame,
            origin,
            plot,
            plot.bottom() - 16.,
            palette.fg.opacity(0.75),
            window,
            cx,
        );
    }
}

fn zones(frame: &Frame, origin: Point<Pixels>, plot: Plot, window: &mut Window, cx: &mut App) {
    let palette = frame.palette;
    dividers(
        origin,
        plot,
        2.,
        plot.bottom(),
        palette.fg.opacity(0.11),
        window,
    );
    zone_names(
        frame,
        origin,
        plot,
        8.,
        palette.muted.opacity(0.85),
        window,
        cx,
    );
    for db in [-24., -48., -72.] {
        let y = plot.y(db);
        hline(
            origin,
            plot.left,
            plot.width,
            y,
            palette.fg.opacity(0.07),
            window,
        );
        let line = shape(
            window,
            db_label(db),
            frame.mono_font,
            9.,
            palette.muted.opacity(0.8),
        );
        put(
            &line,
            origin,
            plot.left + 3.,
            y - 7.,
            Align::Left,
            9.,
            window,
            cx,
        );
    }
    curve(
        frame,
        origin,
        plot,
        frame.analyzer.levels(),
        palette.accent,
        Some((0.3, 0.02)),
        Some((1.5, 1.)),
        window,
    );
    curve(
        frame,
        origin,
        plot,
        frame.analyzer.peaks(),
        palette.fg,
        None,
        Some((0.9, 0.3)),
        window,
    );
    hline(
        origin,
        plot.left,
        plot.width,
        plot.bottom(),
        palette.fg.opacity(0.16),
        window,
    );
    frequency_labels(
        frame,
        origin,
        plot,
        plot.bottom() + 10.,
        "20 Hz",
        "20k",
        window,
        cx,
    );
    readout(
        frame,
        origin,
        plot,
        plot.right() - 4.,
        plot.top + 9.,
        window,
        cx,
    );
}

fn analyzer(
    frame: &Frame,
    origin: Point<Pixels>,
    plot: Plot,
    height: f32,
    window: &mut Window,
    cx: &mut App,
) {
    let palette = frame.palette;
    for (i, zone) in ZONES.iter().enumerate() {
        if i % 2 == 1 {
            let x0 = plot.x(zone.low);
            rect(
                origin,
                x0,
                0.,
                plot.x(zone.high) - x0,
                plot.bottom(),
                palette.fg.opacity(0.028),
                window,
            );
        }
    }
    let mut decade = 10.;
    while decade <= 10_000. {
        for m in 1..=9 {
            let hz = decade * m as f32;
            if (spectrum::MIN_HZ..=spectrum::MAX_HZ).contains(&hz) {
                let alpha = if m == 1 { 0.1 } else { 0.04 };
                vline(
                    origin,
                    plot.x(hz),
                    plot.top,
                    plot.bottom(),
                    palette.fg.opacity(alpha),
                    window,
                );
            }
        }
        decade *= 10.;
    }
    let mut db = plot.top_db;
    while db >= plot.bottom_db {
        let alpha = if (db as i32) % 12 == 0 { 0.085 } else { 0.035 };
        hline(
            origin,
            plot.left,
            plot.width,
            plot.y(db),
            palette.fg.opacity(alpha),
            window,
        );
        db -= 6.;
    }
    dividers(
        origin,
        plot,
        0.,
        plot.bottom(),
        palette.fg.opacity(0.13),
        window,
    );
    for (i, zone) in ZONES.iter().enumerate() {
        let center = (plot.x(zone.low) + plot.x(zone.high)) / 2.;
        let room = plot.x(zone.high) - plot.x(zone.low);
        let name = shape(
            window,
            SharedString::new_static(zone.name),
            frame.name_font,
            9.5,
            palette.fg.opacity(0.78),
        );
        if fits(&name, room) {
            put(&name, origin, center, 10., Align::Center, 9.5, window, cx);
        }
        if let Some(text) = frame.zone_text.get(i) {
            let level = shape(window, text.clone(), frame.mono_font, 10., palette.muted);
            if fits(&level, room) {
                put(&level, origin, center, 24., Align::Center, 10., window, cx);
            }
        }
    }
    hline(
        origin,
        plot.left,
        plot.width,
        plot.top,
        palette.fg.opacity(0.13),
        window,
    );

    let mask = ContentMask {
        bounds: plot.bounds(origin),
    };
    window.with_content_mask(Some(mask), |window| {
        curve(
            frame,
            origin,
            plot,
            frame.analyzer.levels(),
            palette.accent,
            Some((0.34, 0.03)),
            Some((1.4, 1.)),
            window,
        );
        curve(
            frame,
            origin,
            plot,
            frame.analyzer.peaks(),
            palette.fg,
            None,
            Some((0.9, 0.36)),
            window,
        );
    });
    hline(
        origin,
        plot.left,
        plot.width,
        plot.bottom(),
        palette.fg.opacity(0.2),
        window,
    );

    let mut db = plot.top_db;
    while db >= plot.bottom_db {
        let line = shape(window, db_label(db), frame.mono_font, 9.5, palette.muted);
        put(
            &line,
            origin,
            plot.right() + 7.,
            plot.y(db),
            Align::Left,
            9.5,
            window,
            cx,
        );
        db -= 12.;
    }
    let unit = shape(
        window,
        SharedString::new_static("dB"),
        frame.mono_font,
        9.5,
        palette.muted,
    );
    put(
        &unit,
        origin,
        plot.right() + 7.,
        24.,
        Align::Left,
        9.5,
        window,
        cx,
    );
    frequency_labels(
        frame,
        origin,
        plot,
        plot.bottom() + 11.,
        "20",
        "20k Hz",
        window,
        cx,
    );

    let legend_y = height - 8.;
    let readout_right = plot.right() + ANALYZER_GUTTER - 2.;
    let readout_left = readout(frame, origin, plot, readout_right, legend_y, window, cx);
    let legend = shape(
        window,
        frame.legend.clone(),
        frame.mono_font,
        10.,
        palette.muted,
    );
    let room = readout_left.unwrap_or(readout_right) - plot.left;
    if fits(&legend, room) {
        put(
            &legend,
            origin,
            plot.left,
            legend_y,
            Align::Left,
            10.,
            window,
            cx,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn curve(
    frame: &Frame,
    origin: Point<Pixels>,
    plot: Plot,
    values: &[f32],
    color: Hsla,
    fill_alpha: Option<(f32, f32)>,
    stroke: Option<(f32, f32)>,
    window: &mut Window,
) {
    let line = trace(plot, frame.analyzer.frequencies(), values);
    if line.len() < 2 {
        return;
    }
    let rainbow = frame.palette.rainbow && color == frame.palette.accent;
    if let Some((top, bottom)) = fill_alpha {
        let fill = if rainbow {
            let a = (top + bottom) / 2.;
            linear_gradient(
                90.,
                linear_color_stop(hue(0., a), 0.),
                linear_color_stop(hue(1., a), 1.),
            )
        } else {
            linear_gradient(
                180.,
                linear_color_stop(color.opacity(top), 0.),
                linear_color_stop(color.opacity(bottom), 1.),
            )
        };
        window.paint_path(fill_path(origin, plot, &line), fill);
    }
    if let Some((width, alpha)) = stroke
        && let Some(path) = stroke_path(origin, plot, &line, width)
    {
        if rainbow {
            window.paint_path(
                path,
                linear_gradient(
                    90.,
                    linear_color_stop(hue(0., alpha), 0.),
                    linear_color_stop(hue(1., alpha), 1.),
                ),
            );
        } else {
            window.paint_path(path, color.opacity(alpha));
        }
    }
}

fn trace(plot: Plot, freqs: &[f32], values: &[f32]) -> Vec<Point<f32>> {
    let count = freqs.len().min(values.len());
    let mut line = Vec::with_capacity(count * 3);
    if count == 0 {
        return line;
    }
    let at = |i: usize| {
        let x = plot.x(freqs[i]);
        point(x, plot.y(values[i]).min(plot.floor(x)))
    };
    let mut prev = at(0);
    let mut start = prev;
    line.push(prev);
    for i in 1..count {
        let next = at(i);
        let end = point((prev.x + next.x) / 2., (prev.y + next.y) / 2.);
        let bend = (start.x - 2. * prev.x + end.x).hypot(start.y - 2. * prev.y + end.y);
        let steps = ((bend / (4. * FLATNESS)).sqrt().ceil() as usize).clamp(1, MAX_STEPS);
        for k in 1..=steps {
            let t = k as f32 / steps as f32;
            let u = 1. - t;
            line.push(point(
                u * u * start.x + 2. * u * t * prev.x + t * t * end.x,
                u * u * start.y + 2. * u * t * prev.y + t * t * end.y,
            ));
        }
        start = end;
        prev = next;
    }
    line.push(prev);
    line
}

fn fill_path(origin: Point<Pixels>, plot: Plot, line: &[Point<f32>]) -> Path<Pixels> {
    let at = |x: f32, y: f32| point(origin.x + px(x), origin.y + px(y));
    let mut path = Path::new(at(line[0].x, line[0].y));
    path.vertices.reserve(line.len() * 6);
    for pair in line.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let (top_a, top_b) = (at(a.x, a.y), at(b.x, b.y));
        let (bottom_a, bottom_b) = (at(a.x, plot.floor(a.x)), at(b.x, plot.floor(b.x)));
        path.push_triangle((top_a, top_b, bottom_b), SOLID);
        path.push_triangle((top_a, bottom_b, bottom_a), SOLID);
    }
    path
}

fn stroked_runs(plot: Plot, line: &[Point<f32>]) -> impl Iterator<Item = &[Point<f32>]> {
    let hidden = move |pair: &[Point<f32>]| plot.on_arc(pair[0]) && plot.on_arc(pair[1]);
    let mut rest = line;
    std::iter::from_fn(move || {
        let skip = rest.windows(2).take_while(|pair| hidden(pair)).count();
        rest = &rest[skip..];
        if rest.len() < 2 {
            return None;
        }
        let len = rest.windows(2).take_while(|pair| !hidden(pair)).count();
        let run = &rest[..=len];
        rest = &rest[len..];
        Some(run)
    })
}

fn stroke_path(
    origin: Point<Pixels>,
    plot: Plot,
    line: &[Point<f32>],
    width: f32,
) -> Option<Path<Pixels>> {
    let half = width / 2.;
    let normal = |a: Point<f32>, b: Point<f32>| {
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let len = dx.hypot(dy);
        (len > 1e-3).then(|| point(-dy / len, dx / len))
    };
    let at = |x: f32, y: f32| point(origin.x + px(x), origin.y + px(y));
    let mut path: Option<Path<Pixels>> = None;
    for run in stroked_runs(plot, line) {
        let mut last = None;
        for (j, &q) in run.iter().enumerate() {
            let incoming = j.checked_sub(1).and_then(|i| normal(run[i], q));
            let outgoing = run.get(j + 1).and_then(|&b| normal(q, b));
            let n = match (incoming, outgoing) {
                (Some(a), Some(b)) => {
                    let (mx, my) = (a.x + b.x, a.y + b.y);
                    let len = mx.hypot(my);
                    if len < 1e-3 {
                        b
                    } else {
                        let scale = len / (mx * b.x + my * b.y).max(MITER_MIN * len);
                        point(mx / len * scale, my / len * scale)
                    }
                }
                (Some(n), None) | (None, Some(n)) => n,
                (None, None) => continue,
            };
            let left = at(q.x + n.x * half, q.y + n.y * half);
            let right = at(q.x - n.x * half, q.y - n.y * half);
            if let Some((left_0, right_0)) = last {
                let path = path.get_or_insert_with(|| {
                    let mut path = Path::new(left_0);
                    path.vertices.reserve(line.len() * 6);
                    path
                });
                path.push_triangle((left_0, right_0, left), SOLID);
                path.push_triangle((right_0, right, left), SOLID);
            }
            last = Some((left, right));
        }
    }
    path
}

fn rect(origin: Point<Pixels>, x: f32, y: f32, w: f32, h: f32, color: Hsla, window: &mut Window) {
    window.paint_quad(fill(
        Bounds::new(
            point(origin.x + px(x), origin.y + px(y)),
            size(px(w), px(h)),
        ),
        color,
    ));
}

fn hline(origin: Point<Pixels>, x: f32, w: f32, y: f32, color: Hsla, window: &mut Window) {
    rect(origin, x, y - 0.5, w, 1., color, window);
}

fn vline(origin: Point<Pixels>, x: f32, y0: f32, y1: f32, color: Hsla, window: &mut Window) {
    rect(origin, x - 0.5, y0, 1., y1 - y0, color, window);
}

fn dividers(origin: Point<Pixels>, plot: Plot, y0: f32, y1: f32, color: Hsla, window: &mut Window) {
    for zone in &ZONES[1..] {
        vline(origin, plot.x(zone.low), y0, y1, color, window);
    }
}

fn zone_names(
    frame: &Frame,
    origin: Point<Pixels>,
    plot: Plot,
    y: f32,
    color: Hsla,
    window: &mut Window,
    cx: &mut App,
) {
    for zone in &ZONES {
        let line = shape(
            window,
            SharedString::new_static(zone.name),
            frame.name_font,
            9.,
            color,
        );
        let center = (plot.x(zone.low) + plot.x(zone.high)) / 2.;
        if fits(&line, plot.x(zone.high) - plot.x(zone.low)) {
            put(&line, origin, center, y, Align::Center, 9., window, cx);
        }
    }
}

fn fits(line: &ShapedLine, room: f32) -> bool {
    f32::from(line.width()) + LABEL_PAD * 2. <= room
}

#[allow(clippy::too_many_arguments)]
fn frequency_labels(
    frame: &Frame,
    origin: Point<Pixels>,
    plot: Plot,
    y: f32,
    first: &'static str,
    last: &'static str,
    window: &mut Window,
    cx: &mut App,
) {
    let muted = frame.palette.muted;
    let first = shape(
        window,
        SharedString::new_static(first),
        frame.ui_font,
        9.5,
        muted,
    );
    let last = shape(
        window,
        SharedString::new_static(last),
        frame.ui_font,
        9.5,
        muted,
    );
    let free = (
        plot.left + f32::from(first.width()) + LABEL_PAD,
        plot.right() - f32::from(last.width()) - LABEL_PAD,
    );
    for (hz, text) in TICKS {
        let line = shape(
            window,
            SharedString::new_static(text),
            frame.ui_font,
            9.5,
            muted,
        );
        let half = f32::from(line.width()) / 2.;
        let x = plot.x(hz);
        if x - half >= free.0 && x + half <= free.1 {
            put(&line, origin, x, y, Align::Center, 9.5, window, cx);
        }
    }
    put(&first, origin, plot.left, y, Align::Left, 9.5, window, cx);
    put(
        &last,
        origin,
        plot.right(),
        y,
        Align::Right,
        9.5,
        window,
        cx,
    );
}

fn readout(
    frame: &Frame,
    origin: Point<Pixels>,
    plot: Plot,
    right: f32,
    y: f32,
    window: &mut Window,
    cx: &mut App,
) -> Option<f32> {
    let (i, text) = frame.readout?;
    let freqs = frame.analyzer.frequencies();
    let levels = frame.analyzer.levels();
    if i >= freqs.len() || i >= levels.len() {
        return None;
    }
    let (hz, db) = (freqs[i], levels[i]);
    let px_x = plot.x(hz);
    vline(
        origin,
        px_x,
        plot.top,
        plot.bottom(),
        frame.palette.fg.opacity(0.28),
        window,
    );
    let dot = 3.;
    let dy = plot.y(db);
    window.paint_quad(
        fill(
            Bounds::new(
                point(origin.x + px(px_x - dot), origin.y + px(dy - dot)),
                size(px(dot * 2.), px(dot * 2.)),
            ),
            frame.palette.accent,
        )
        .corner_radii(px(dot)),
    );
    let line = shape(
        window,
        text.clone(),
        frame.mono_font,
        10.5,
        frame.palette.fg,
    );
    put(&line, origin, right, y, Align::Right, 10.5, window, cx);
    Some(right - f32::from(line.width()))
}

fn shape(
    window: &mut Window,
    text: SharedString,
    font: &Font,
    size: f32,
    color: Hsla,
) -> ShapedLine {
    let run = TextRun {
        len: text.len(),
        font: font.clone(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(text, px(size), &[run], None)
}

#[allow(clippy::too_many_arguments)]
fn put(
    line: &ShapedLine,
    origin: Point<Pixels>,
    x: f32,
    y_center: f32,
    align: Align,
    size: f32,
    window: &mut Window,
    cx: &mut App,
) {
    let line_height = size * 1.3;
    let width = f32::from(line.width());
    let left = match align {
        Align::Left => x,
        Align::Center => x - width / 2.,
        Align::Right => x - width,
    };
    let at = point(
        origin.x + px(left),
        origin.y + px(y_center - line_height / 2.),
    );
    if let Err(e) = line.paint(at, px(line_height), TextAlign::Left, None, window, cx) {
        log::debug!("spectrum: label paint failed: {e}");
    }
}

pub fn semibold(font: &Font) -> Font {
    Font {
        weight: FontWeight::SEMIBOLD,
        ..font.clone()
    }
}

fn db_label(db: f32) -> SharedString {
    match db as i32 {
        -12 => SharedString::new_static("−12"),
        -24 => SharedString::new_static("−24"),
        -36 => SharedString::new_static("−36"),
        -48 => SharedString::new_static("−48"),
        -60 => SharedString::new_static("−60"),
        -72 => SharedString::new_static("−72"),
        -84 => SharedString::new_static("−84"),
        -96 => SharedString::new_static("−96"),
        other => format!("−{}", -other).into(),
    }
}

pub fn db_value(db: f32) -> String {
    if db <= -199. {
        return "—".into();
    }
    let sign = if db < -0.05 {
        "−"
    } else if db > 0.05 {
        "+"
    } else {
        ""
    };
    format!("{sign}{:.1}", db.abs())
}

fn hz_label(hz: f32) -> String {
    if hz < 100. {
        format!("{hz:.1} Hz")
    } else if hz < 1_000. {
        format!("{hz:.0} Hz")
    } else if hz < 10_000. {
        format!("{:.2} kHz", hz / 1_000.)
    } else {
        format!("{:.1} kHz", hz / 1_000.)
    }
}

fn note(hz: f32) -> String {
    let midi = (69. + 12. * (hz / 440.).log2()).round() as i32;
    let name = NOTES[midi.rem_euclid(12) as usize];
    format!("{name}{}", midi.div_euclid(12) - 1)
}

// ---- bar styles: Monstercat, SoundCloud, Dubstep Gutter -------------------

/// Fold `values` across `BAR_BAND` into `count` buckets, each 0..=1 of the
/// style's dB range (loudest point in each bucket wins).
fn bar_values(freqs: &[f32], values: &[f32], plot: Plot, count: usize) -> Vec<f32> {
    fold_bars(freqs, values, (plot.top_db, plot.bottom_db), count)
}

/// The style's dB range, its top moved down by `gain_db` (bars reach higher),
/// as the bar styles draw it.
pub(super) fn bar_range(style: SpectrumStyle, gain_db: f32) -> (f32, f32) {
    let (top, bottom) = range(style);
    (top - gain_db, bottom)
}

/// Fold a spectrum (`freqs` / `values` in dB) across `BAR_BAND` into `count`
/// bars, each 0..=1 of `(top_db, bottom_db)`: the loudest point in a bar wins,
/// and a bar no point lands in takes the blend of its neighbours.
/// Fold `freqs`/`values` into `count` bars across `BAR_BAND` into `out`
/// (reusing its allocation), each 0..=1 of `(top_db, bottom_db)`.
pub(super) fn fold_bars_into(
    freqs: &[f32],
    values: &[f32],
    (top_db, bottom_db): (f32, f32),
    count: usize,
    out: &mut Vec<f32>,
) {
    out.clear();
    if count == 0 {
        return;
    }
    out.resize(count, f32::NAN);
    let (lo, hi) = (position(BAR_BAND.0), position(BAR_BAND.1));
    let inv_pos = 1. / (hi - lo);
    let inv_db = 1. / (top_db - bottom_db);
    let count_f = count as f32;
    for (&hz, &db) in freqs.iter().zip(values) {
        let t = (position(hz) - lo) * inv_pos;
        if !(0. ..1.).contains(&t) {
            continue;
        }
        let i = ((t * count_f) as usize).min(count - 1);
        let v = ((db - bottom_db) * inv_db).clamp(0., 1.);
        out[i] = if out[i].is_nan() { v } else { out[i].max(v) };
    }
    // a bar no point landed in takes the average of its neighbours
    for i in 0..count {
        if out[i].is_nan() {
            let prev = (0..i).rev().find(|&j| !out[j].is_nan());
            let next = (i + 1..count).find(|&j| !out[j].is_nan());
            out[i] = match (prev, next) {
                (Some(a), Some(b)) => {
                    let t = (i - a) as f32 / (b - a) as f32;
                    out[a] * (1. - t) + out[b] * t
                }
                (Some(a), None) => out[a],
                (None, Some(b)) => out[b],
                (None, None) => 0.,
            };
        }
    }
}

pub(super) fn fold_bars(
    freqs: &[f32],
    values: &[f32],
    range: (f32, f32),
    count: usize,
) -> Vec<f32> {
    let mut bars = Vec::with_capacity(count);
    fold_bars_into(freqs, values, range, count, &mut bars);
    bars
}

/// The spectrum folded into `count` bars across `BAR_BAND`, each 0..=1 of
/// the style's range (the loudest point in the bar wins).
fn bar_levels(frame: &Frame, plot: Plot, count: usize) -> Vec<f32> {
    bar_values(
        frame.analyzer.frequencies(),
        frame.analyzer.levels(),
        plot,
        count,
    )
}

/// The "monstercat filter": every bar lifts its neighbours by its own height
/// divided by `falloff` per bar of distance, so peaks read as smooth hills.
pub(super) fn monstercat_filter(bars: &mut [f32], falloff: f32) {
    let n = bars.len();
    for z in 0..n {
        let mut v = bars[z];
        for b in bars[..z].iter_mut().rev() {
            v /= falloff;
            if v <= *b {
                break;
            }
            *b = v;
        }
        let mut v = bars[z];
        for b in bars.iter_mut().take(n).skip(z + 1) {
            v /= falloff;
            if v <= *b {
                break;
            }
            *b = v;
        }
    }
}

fn push_quad(path: &mut Option<Path<Pixels>>, corners: [Point<Pixels>; 4]) {
    let [a, b, c, d] = corners;
    let path = path.get_or_insert_with(|| Path::new(a));
    path.push_triangle((a, b, c), SOLID);
    path.push_triangle((a, c, d), SOLID);
}

fn push_rect(
    path: &mut Option<Path<Pixels>>,
    origin: Point<Pixels>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
) {
    if w <= 0. || h <= 0. {
        return;
    }
    let at = |x: f32, y: f32| point(origin.x + px(x), origin.y + px(y));
    push_quad(
        path,
        [at(x, y), at(x + w, y), at(x + w, y + h), at(x, y + h)],
    );
}

fn circle(origin: Point<Pixels>, cx: f32, cy: f32, r: f32, color: Hsla, window: &mut Window) {
    if r <= 0. {
        return;
    }
    window.paint_quad(
        fill(
            Bounds::new(
                point(origin.x + px(cx - r), origin.y + px(cy - r)),
                size(px(r * 2.), px(r * 2.)),
            ),
            color,
        )
        .corner_radii(px(r)),
    );
}

/// Monstercat: chunky flat-topped bars in the accent colour (which follows
/// the cover with the adaptive theme), smoothed into hills, standing on a
/// row of small resting blocks.
fn monstercat(frame: &Frame, origin: Point<Pixels>, plot: Plot, window: &mut Window) {
    let accent = frame.palette.accent;
    let count = ((plot.width / 15.).round() as usize).clamp(24, 96);
    let mut bars = bar_levels(frame, plot, count);
    monstercat_filter(&mut bars, 1.5);
    let slot = plot.width / count as f32;
    let bar_w = (slot * 0.74).max(2.);
    let pad = (slot - bar_w) / 2.;
    let rest = (bar_w * 0.45).clamp(2., 6.);
    let room = plot.height - 2.;
    let mut batch = Batch::new(frame.palette.rainbow);
    for (i, &v) in bars.iter().enumerate() {
        let h = rest + v.powf(1.15) * (room - rest);
        let x = plot.left + i as f32 * slot + pad;
        let t = i as f32 / (count - 1) as f32;
        push_rect(batch.slot(t), origin, x, plot.bottom() - h, bar_w, h);
    }
    let rainbow = frame.palette.rainbow;
    batch.paint(window, |t| {
        if rainbow {
            hue(t, 1.).into()
        } else {
            accent.into()
        }
    });
}

/// SoundCloud: a dense comb of thin orange bars with a faded reflection
/// under a thin gap, like its waveform player.
fn soundcloud(frame: &Frame, origin: Point<Pixels>, plot: Plot, window: &mut Window) {
    let (orange_top, orange_bottom): (Hsla, Hsla) = if frame.palette.themed {
        (gpui::rgb(0xff7a1a).into(), gpui::rgb(0xff3300).into())
    } else {
        let c = frame.palette.accent;
        (c, gpui::hsla(c.h, c.s, (c.l * 0.72).max(0.), c.a))
    };
    let rainbow = frame.palette.rainbow;
    let count = ((plot.width / 3.).floor() as usize).clamp(32, 600);
    let raw = bar_levels(frame, plot, count);
    // a light 3-tap blur keeps it looking like a waveform, not noise
    let bars: Vec<f32> = (0..count)
        .map(|i| {
            let a = raw[i.saturating_sub(1)];
            let c = raw[(i + 1).min(count - 1)];
            (a + raw[i] * 2. + c) / 4.
        })
        .collect();
    let slot = plot.width / count as f32;
    let bar_w = (slot * 0.66).max(1.);
    let split = plot.top + plot.height * 0.7;
    let (up, down) = (split - plot.top - 1., plot.bottom() - split - 2.);
    let (mut top, mut low) = (Batch::new(rainbow), Batch::new(rainbow));
    for (i, &v) in bars.iter().enumerate() {
        let x = plot.left + i as f32 * slot;
        let v = 0.04 + v.powf(1.3) * 0.96;
        let t = i as f32 / (count - 1) as f32;
        push_rect(top.slot(t), origin, x, split - 1. - v * up, bar_w, v * up);
        push_rect(low.slot(t), origin, x, split + 1., bar_w, v * down);
    }
    top.paint(window, |t| {
        if rainbow {
            hue(t, 1.).into()
        } else {
            linear_gradient(
                180.,
                linear_color_stop(orange_top, 0.),
                linear_color_stop(orange_bottom, 1.),
            )
        }
    });
    low.paint(window, |t| {
        if rainbow {
            linear_gradient(
                180.,
                linear_color_stop(hue(t, 0.4), 0.),
                linear_color_stop(hue(t, 0.06), 1.),
            )
        } else {
            linear_gradient(
                180.,
                linear_color_stop(orange_bottom.opacity(0.42), 0.),
                linear_color_stop(orange_top.opacity(0.08), 1.),
            )
        }
    });
}

/// Dubstep Gutter / Trap Nation: bars radiating around a disc, mirrored left
/// and right with the bass at the top; the disc and its glow pulse with the
/// kick. Two layers: a wide accent layer behind a thinner light one.
fn gutter(frame: &Frame, origin: Point<Pixels>, plot: Plot, window: &mut Window) {
    let accent = frame.palette.accent;
    let light = frame.palette.fg;
    let side = 64usize;
    let mut bars = bar_levels(frame, plot, side);
    monstercat_filter(&mut bars, 1.35);
    let bass = bars[..side / 8]
        .iter()
        .copied()
        .fold(0., f32::max)
        .powf(2.2);
    let (cx, cy) = (plot.left + plot.width / 2., plot.top + plot.height / 2.);
    let reach = plot.width.min(plot.height) / 2. - 2.;
    let radius = reach * 0.46 * (1. + 0.07 * bass);
    let room = reach - radius;
    for (k, alpha) in [(1.5, 0.05), (1.3, 0.08), (1.14, 0.12)] {
        circle(
            origin,
            cx,
            cy,
            radius * (k + 0.1 * bass),
            accent.opacity(alpha * (0.5 + bass)),
            window,
        );
    }
    let total = side * 2;
    let step = std::f32::consts::TAU / total as f32;
    let rainbow = frame.palette.rainbow;
    let mut back = Batch::new(rainbow);
    let mut front = None;
    let at = |x: f32, y: f32| point(origin.x + px(x), origin.y + px(y));
    for j in 0..total {
        // 0 at the top, clockwise; the left half mirrors the right
        let i = if j < side { j } else { total - 1 - j };
        let v = bars[i];
        let theta = (j as f32 + 0.5) * step;
        let (s, c) = theta.sin_cos();
        let (dx, dy) = (s, -c);
        let (nx, ny) = (c, s);
        let bar = |path: &mut Option<Path<Pixels>>, len: f32, half: f32, from: f32| {
            let (b0, b1) = (radius + from, radius + from + len);
            push_quad(
                path,
                [
                    at(cx + dx * b0 + nx * half, cy + dy * b0 + ny * half),
                    at(cx + dx * b1 + nx * half, cy + dy * b1 + ny * half),
                    at(cx + dx * b1 - nx * half, cy + dy * b1 - ny * half),
                    at(cx + dx * b0 - nx * half, cy + dy * b0 - ny * half),
                ],
            );
        };
        let arc = radius * step;
        let len = 2. + v.powf(1.25) * room * 0.92;
        bar(
            back.slot(i as f32 / (side - 1) as f32),
            len * 1.12,
            arc * 0.42,
            1.,
        );
        bar(&mut front, len * 0.82, arc * 0.2, 3.);
    }
    back.paint(window, |t| {
        if rainbow {
            hue(t, 0.95).into()
        } else {
            accent.opacity(0.9).into()
        }
    });
    if let Some(path) = front {
        window.paint_path(path, light.opacity(0.85));
    }
    circle(origin, cx, cy, radius, accent, window);
    circle(
        origin,
        cx,
        cy,
        radius - 2.5,
        gpui::black().opacity(0.88),
        window,
    );
    circle(
        origin,
        cx,
        cy,
        radius * (0.16 + 0.1 * bass),
        accent.opacity(0.85),
        window,
    );
}

fn braindance_bar_count(width: f32) -> usize {
    ((width / 11.).round() as usize).clamp(32, 96)
}

fn braindance_readout(
    frame: &Frame,
    origin: Point<Pixels>,
    plot: Plot,
    y: f32,
    window: &mut Window,
    cx: &mut App,
) -> Option<f32> {
    let (i, text) = frame.readout?;
    let freqs = frame.analyzer.frequencies();
    let levels = frame.analyzer.levels();
    if i >= freqs.len() || i >= levels.len() {
        return None;
    }
    let (hz, db) = (freqs[i], levels[i]);
    let (lo, hi) = (position(BAR_BAND.0), position(BAR_BAND.1));
    let frac = ((position(hz) - lo) / (hi - lo)).clamp(0., 1.);
    let px_x = plot.left + frac * plot.width;
    vline(
        origin,
        px_x,
        plot.top,
        plot.bottom(),
        frame.palette.signal.opacity(0.42),
        window,
    );
    let dot = 2.5;
    let dy = plot.y(db);
    window.paint_quad(fill(
        Bounds::new(
            point(origin.x + px(px_x - dot), origin.y + px(dy - dot)),
            size(px(dot * 2.), px(dot * 2.)),
        ),
        frame.palette.signal,
    ));
    let line = shape(
        window,
        text.clone(),
        frame.mono_font,
        10.5,
        frame.palette.fg,
    );
    put(
        &line,
        origin,
        plot.right(),
        y,
        Align::Right,
        10.5,
        window,
        cx,
    );
    Some(plot.right() - f32::from(line.width()))
}

/// Braindance: Cyberpunk 2077 segmented LED telemetry console with inactive
/// grid cells, dual-band energy colouring, true held peak caps, an optical
/// sweep line, frequency notches, and mono hover telemetry.
fn braindance(
    frame: &Frame,
    origin: Point<Pixels>,
    plot: Plot,
    height: f32,
    window: &mut Window,
    cx: &mut App,
) {
    let count = braindance_bar_count(plot.width);
    let bars = bar_levels(frame, plot, count);
    let peaks = bar_values(
        frame.analyzer.frequencies(),
        frame.analyzer.peaks(),
        plot,
        count,
    );
    let bass = bars[..((count / 8).max(1))]
        .iter()
        .copied()
        .fold(0., f32::max)
        .powf(1.8);

    let slot = plot.width / count as f32;
    let bar_w = (slot * 0.72).max(2.);
    let pad = (slot - bar_w) * 0.5;
    let seg_h = 4.0_f32;
    let seg_gap = 1.5_f32;
    let pitch = seg_h + seg_gap;
    let max_segs = ((plot.height - 2.) / pitch).floor().max(1.) as usize;

    let p = frame.palette;
    let (low_col, hot_col, peak_col, peak_backing) = if p.themed {
        if p.is_dark {
            // Night City: Kiroshi cyan body -> Coral red hot peaks -> Cyber Yellow held caps
            (p.signal, p.accent, p.yellow, None)
        } else {
            // Trauma Team: Medical teal body -> Emergency crimson hot peaks -> Yellow/Ink caps
            (p.accent, p.signal, p.yellow, Some(p.yellow_ink))
        }
    } else {
        (p.accent, p.accent, p.fg, None)
    };
    let grid_col = if p.is_dark {
        p.fg.opacity(0.055)
    } else {
        p.fg.opacity(0.065)
    };
    let rainbow = p.rainbow;

    let mut inactive = None;
    let mut ghost = None;
    let mut body = Batch::new(rainbow);
    let mut hot = Batch::new(rainbow);
    let mut peak_back_path = None;
    let mut peak_path = None;

    for (i, (&bar_v, &peak_v)) in bars.iter().zip(&peaks).enumerate() {
        let x = plot.left + i as f32 * slot + pad;
        let t = i as f32 / (count - 1).max(1) as f32;
        let lit = ((bar_v.powf(1.05) * max_segs as f32).round() as usize).min(max_segs);
        let hot_threshold = ((max_segs as f32) * 0.68).ceil() as usize;

        for s in 0..max_segs {
            let y = plot.bottom() - (s + 1) as f32 * pitch + seg_gap;
            if s < lit {
                if p.is_dark && p.themed && bass > 0.14 && s + 1 >= lit.saturating_sub(2) {
                    push_rect(&mut ghost, origin, x - 1.5, y, bar_w, seg_h);
                }
                if s >= hot_threshold && !rainbow && p.themed {
                    push_rect(hot.slot(t), origin, x, y, bar_w, seg_h);
                } else {
                    push_rect(body.slot(t), origin, x, y, bar_w, seg_h);
                }
            } else {
                push_rect(&mut inactive, origin, x, y, bar_w, seg_h);
            }
        }

        let peak_seg = ((peak_v.powf(1.05) * max_segs as f32).round() as usize)
            .max(lit)
            .min(max_segs);
        if peak_seg > 0 {
            let py = plot.bottom() - peak_seg as f32 * pitch + seg_gap;
            if peak_backing.is_some() {
                push_rect(
                    &mut peak_back_path,
                    origin,
                    x - 0.5,
                    py - 0.5,
                    bar_w + 1.,
                    3.5,
                );
            }
            push_rect(&mut peak_path, origin, x, py, bar_w, 2.5);
        }
    }

    if let Some(path) = inactive {
        window.paint_path(path, grid_col);
    }
    if let Some(path) = ghost {
        window.paint_path(path, p.accent.opacity((0.18 + 0.25 * bass).min(0.45)));
    }
    body.paint(window, |t| {
        if rainbow {
            hue(t, 0.92).into()
        } else {
            low_col.opacity(0.92).into()
        }
    });
    hot.paint(window, |t| {
        if rainbow {
            hue(t, 0.96).into()
        } else {
            hot_col.opacity(0.96).into()
        }
    });
    if let (Some(back), Some(path)) = (peak_backing, peak_back_path) {
        window.paint_path(path, back.opacity(0.85));
    }
    if let Some(path) = peak_path {
        window.paint_path(path, peak_col);
    }

    // Subtle horizontal optical sweep beam in Dark mode when signal is active
    if p.is_dark && !frame.reduce_motion && bass > 0.02 {
        let sweep_y = plot.top + frame.sweep_phase * plot.height;
        window.paint_quad(fill(
            Bounds::new(
                point(origin.x + px(plot.left), origin.y + px(sweep_y)),
                size(px(plot.width), px(1.)),
            ),
            p.signal.opacity(0.16),
        ));
    }

    // Optical baseline + low/mid/high frequency notches
    let base_y = plot.bottom() + 1.;
    window.paint_quad(fill(
        Bounds::new(
            point(origin.x + px(plot.left), origin.y + px(base_y)),
            size(px(plot.width), px(1.)),
        ),
        p.muted.opacity(0.45),
    ));
    let (lo, hi) = (position(BAR_BAND.0), position(BAR_BAND.1));
    for hz in [120.0_f32, 600.0, 2_500.0, 8_000.0] {
        let frac = ((position(hz) - lo) / (hi - lo)).clamp(0., 1.);
        let tx = plot.left + frac * plot.width;
        window.paint_quad(fill(
            Bounds::new(
                point(origin.x + px(tx), origin.y + px(base_y - 2.)),
                size(px(1.5), px(5.)),
            ),
            p.signal.opacity(0.85),
        ));
    }

    // Bottom mono HUD status ruler (opaque muted_fg for full WCAG contrast)
    let ruler_y = (plot.bottom() + height) * 0.5 + 1.;
    let badge = shape(
        window,
        SharedString::new_static("BD // TELEMETRY"),
        frame.mono_font,
        9.5,
        p.muted,
    );
    let badge_right = plot.left + f32::from(badge.width());
    put(
        &badge,
        origin,
        plot.left,
        ruler_y,
        Align::Left,
        9.5,
        window,
        cx,
    );

    let readout_left = braindance_readout(frame, origin, plot, ruler_y, window, cx);
    if readout_left.is_none() && plot.width > 320. {
        let right_label = shape(
            window,
            SharedString::new_static("32 Hz — 14 kHz // LED-PEAK"),
            frame.mono_font,
            9.5,
            p.muted,
        );
        if plot.right() - f32::from(right_label.width()) > badge_right + 16. {
            put(
                &right_label,
                origin,
                plot.right(),
                ruler_y,
                Align::Right,
                9.5,
                window,
                cx,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cover_skin::color::Oklch;

    #[test]
    fn monstercat_filter_turns_a_spike_into_a_hill() {
        let mut bars = [0., 0., 0., 0.9, 0., 0., 0.];
        monstercat_filter(&mut bars, 1.5);
        assert_eq!(bars[3], 0.9);
        assert!((bars[2] - 0.6).abs() < 1e-6 && (bars[4] - 0.6).abs() < 1e-6);
        assert!(bars[0] > 0. && bars[0] < bars[1] && bars[1] < bars[2]);
    }

    #[test]
    fn labels_read_like_the_scale() {
        assert_eq!(db_value(-38.44), "−38.4");
        assert_eq!(db_value(0.), "0.0");
        assert_eq!(db_value(-200.), "—");
        assert_eq!(
            readout_text(SpectrumStyle::Analyzer, 100., -96.).to_string(),
            "100 Hz · G2 · −96.0 dB · BASS"
        );
        assert_eq!(
            readout_text(SpectrumStyle::Analyzer, 100., -150.).to_string(),
            "100 Hz · G2 · — dB · BASS"
        );
        assert_eq!(
            readout_text(SpectrumStyle::Zones, 100., -90.).to_string(),
            "100 Hz · G2 · — dB · BASS"
        );
        assert_eq!(hz_label(56.3), "56.3 Hz");
        assert_eq!(hz_label(1_240.), "1.24 kHz");
        assert_eq!(hz_label(12_500.), "12.5 kHz");
        assert_eq!(note(440.), "A4");
        assert_eq!(note(1_244.5), "D#6");
        assert_eq!(note(27.5), "A0");
    }

    #[test]
    fn fold_bars_keeps_the_loudest_point_and_fills_empty_bars() {
        // a dense spectrum: every bar gets points, the loudest one wins
        let freqs: Vec<f32> = (0..400)
            .map(|i| spectrum::frequency(i as f32 / 399.))
            .collect();
        let mut levels = vec![-90.; freqs.len()];
        let loud = freqs.iter().position(|&hz| hz > 1_000.).unwrap();
        levels[loud] = -10.;
        let bars = fold_bars(&freqs, &levels, (-10., -70.), 16);
        assert_eq!(bars.len(), 16);
        assert_eq!(bars.iter().filter(|&&v| v == 1.).count(), 1);
        assert!(bars.iter().all(|&v| (0. ..=1.).contains(&v)));

        // two points for many bars: the bars between take their blend
        let sparse = fold_bars(&[100., 5_000.], &[-70., -10.], (-10., -70.), 8);
        assert!(sparse.iter().all(|v| !v.is_nan()));
        assert!(sparse.windows(2).all(|w| w[0] <= w[1] + 1e-6), "{sparse:?}");
        assert!(fold_bars(&freqs, &levels, (-10., -70.), 0).is_empty());
    }

    #[test]
    fn bar_range_moves_only_the_top_by_the_gain() {
        let (top, bottom) = range(SpectrumStyle::Monstercat);
        assert_eq!(bar_range(SpectrumStyle::Monstercat, 6.), (top - 6., bottom));
    }

    #[test]
    fn plot_maps_the_range_onto_its_height() {
        let p = plot(SpectrumStyle::Analyzer, 664., 286.);
        assert_eq!(p.y(-12.), ANALYZER_PLOT.0);
        assert_eq!(p.y(-96.), 286. - ANALYZER_PLOT.1);
        assert_eq!(p.y(-300.), p.bottom());
        assert!((p.x(20.) - p.left).abs() < 1e-3);
        assert!((p.x(20_000.) - p.right()).abs() < 1e-3);
    }

    #[test]
    fn cover_curve_spans_the_cover_inside_its_corners() {
        let p = plot(SpectrumStyle::Cover, 300., 90.);
        assert!(p.left < 1. && p.right() > 299.);
        assert!((p.floor(p.left) - (p.bottom() - p.corner)).abs() < 1e-3);
        assert_eq!(p.floor(p.left + p.corner), p.bottom());
        assert_eq!(p.floor(150.), p.bottom());
        let x = p.right() - p.corner * (1. - std::f32::consts::FRAC_1_SQRT_2);
        let (cx, cy) = (p.right() - p.corner, p.bottom() - p.corner);
        assert!(((x - cx).hypot(p.floor(x) - cy) - p.corner).abs() < 1e-3);
        assert_eq!(plot(SpectrumStyle::Zones, 300., 150.).corner, 0.);
    }

    #[test]
    fn the_silhouette_spaces_its_points_out_on_a_wide_strip() {
        assert_eq!(point_step(SpectrumStyle::Silhouette, 900.), 3.);
        for width in [1_200., 3_000., 6_000.] {
            let count = width / point_step(SpectrumStyle::Silhouette, width) + 1.;
            assert!(count <= SILHOUETTE_POINTS + 1., "{width}: {count}");
        }
    }

    #[test]
    fn silhouette_plot_fills_its_strip() {
        let p = plot(SpectrumStyle::Silhouette, 1600., 72.);
        assert_eq!((p.left, p.right(), p.top, p.bottom()), (0., 1600., 0., 72.));
        assert_eq!(p.y(SILHOUETTE_RANGE.0), 0.);
        assert_eq!(p.y(SILHOUETTE_RANGE.1), 72.);
    }

    fn axis(count: usize) -> Vec<f32> {
        (0..count)
            .map(|i| spectrum::frequency(i as f32 / (count - 1) as f32))
            .collect()
    }

    fn area(path: &Path<Pixels>) -> f32 {
        path.vertices
            .chunks(3)
            .map(|t| {
                let [a, b, c] = [0, 1, 2].map(|i| t[i].xy_position.map(f32::from));
                ((b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y)).abs() / 2.
            })
            .sum()
    }

    #[test]
    fn fill_covers_the_area_under_the_curve_once() {
        let p = plot(SpectrumStyle::Zones, 600., 150.);
        let line = trace(p, &axis(300), &[-48.; 300]);
        assert!(line.windows(2).all(|w| w[1].x >= w[0].x));
        let expected = p.width * (p.bottom() - p.y(-48.));
        let got = area(&fill_path(point(px(0.), px(0.)), p, &line));
        assert!(
            (got - expected).abs() < expected * 1e-3,
            "{got} vs {expected}"
        );
    }

    #[test]
    fn stroke_keeps_its_width_on_a_slope() {
        let p = plot(SpectrumStyle::Zones, 600., 150.);
        let levels: Vec<f32> = (0..300).map(|i| -20. - i as f32 * 0.2).collect();
        let line = trace(p, &axis(300), &levels);
        let path = stroke_path(point(px(0.), px(0.)), p, &line, 2.).unwrap();
        let (a, b) = (line[0], line[line.len() - 1]);
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let len = dx.hypot(dy);
        for v in &path.vertices {
            let q = v.xy_position.map(f32::from);
            let distance = ((q.x - a.x) * dy - (q.y - a.y) * dx).abs() / len;
            assert!((distance - 1.).abs() < 1e-2, "{distance}");
        }
    }

    #[test]
    fn cover_stroke_leaves_the_corner_arcs_bare() {
        let p = plot(SpectrumStyle::Cover, 300., 90.);
        let stroke = |level: f32| {
            let line = trace(p, &axis(100), &[level; 100]);
            stroke_path(point(px(0.), px(0.)), p, &line, COVER_STROKE)
                .unwrap()
                .vertices
                .iter()
                .map(|v| v.xy_position.map(f32::from))
                .collect::<Vec<_>>()
        };
        assert!(
            stroke(-200.)
                .iter()
                .all(|q| q.y > p.bottom() - COVER_STROKE * 2.)
        );
        let loud = stroke(-30.);
        assert!(loud.iter().any(|q| q.x < p.left + 1.));
        assert!(loud.iter().any(|q| q.x > p.right() - 1.));
    }

    #[test]
    fn cover_ink_keeps_a_readable_accent_and_relights_only_its_lightness() {
        let accent = to_hsla(
            Oklch {
                l: 0.75,
                c: 0.1,
                h: 265.,
            },
            1.,
        );
        let kept = to_oklch(cover_ink(accent, 0.1));
        assert!((kept.l - 0.75).abs() < 0.01, "{kept:?}");
        let dark = to_oklch(cover_ink(accent, 0.9));
        assert!(dark.l <= COVER_INK_DARK_MAX_L + 0.01, "{dark:?}");
        assert!(
            (dark.h - 265.).abs() < 2. && (dark.c - 0.1).abs() < 0.02,
            "{dark:?}"
        );
        let dim = to_hsla(
            Oklch {
                l: 0.5,
                c: 0.1,
                h: 30.,
            },
            0.5,
        );
        let light = cover_ink(dim, 0.1);
        assert!((light.a - 0.5).abs() < 1e-6);
        let light = to_oklch(light);
        assert!(light.l >= COVER_INK_LIGHT_MIN_L - 0.01, "{light:?}");
        assert!((light.h - 30.).abs() < 2., "{light:?}");
    }

    #[test]
    fn cover_ink_keeps_its_distance_from_a_mid_tone_cover() {
        let accent = to_hsla(
            Oklch {
                l: 0.75,
                c: 0.1,
                h: 265.,
            },
            1.,
        );
        for luma in [0.42, 0.48, 0.52, 0.58] {
            let bottom = oklch(luma, luma, luma).l;
            let ink = to_oklch(cover_ink(accent, luma));
            assert!(
                (ink.l - bottom).abs() >= COVER_INK_GAP - 0.01,
                "{luma}: {ink:?}"
            );
        }
    }

    #[test]
    fn braindance_plot_reserves_its_bottom_ruler_and_uses_peaks() {
        let p = plot(SpectrumStyle::Braindance, 640., 160.);
        assert_eq!(p.left, 0.);
        assert_eq!(p.top, 2.);
        assert_eq!(p.bottom(), 160. - BRAINDANCE_RULER);
        assert!(uses_peaks(SpectrumStyle::Braindance));
        assert!(shows_readout(SpectrumStyle::Braindance));
        assert!(!shows_detail(SpectrumStyle::Braindance));

        let mut analyzer = Analyzer::new();
        analyzer.set_points(256);
        let left_ix = hover_index(SpectrumStyle::Braindance, 640., 160., 4., &analyzer).unwrap();
        let right_ix = hover_index(SpectrumStyle::Braindance, 640., 160., 636., &analyzer).unwrap();
        let left_hz = analyzer.frequencies()[left_ix];
        let right_hz = analyzer.frequencies()[right_ix];
        assert!(left_hz >= BAR_BAND.0 * 0.9 && left_hz < 100., "{left_hz}");
        assert!(
            right_hz > 8_000. && right_hz <= BAR_BAND.1 * 1.1,
            "{right_hz}"
        );
    }
}
