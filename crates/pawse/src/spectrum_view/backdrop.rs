//! The spectrum behind the whole window: the feed's curve folded into soft
//! bars, each painted as one gpui drop shadow (an analytic Gaussian, so the
//! blur costs no render pass and no texture), dimmed, under every surface.

use std::f32::consts::PI;
use std::time::{Duration, Instant};

use gpui::{
    App, BoxShadow, Context, Corners, Entity, Hsla, IntoElement, ParentElement, Render, Styled,
    Subscription, Window, canvas, div, ease_in_out, point, px, size,
};

use super::paint::{self, hue};
use super::{SpectrumView, effective_style};
use crate::settings_store::{SpectrumColor, SpectrumStyle};

const FADE: Duration = Duration::from_millis(280);
/// Below this a bar is not painted (a settled or paused spectrum is invisible).
const MIN_LEVEL: f32 = 0.02;
/// Smallest per-bar change worth triggering a window redraw for (~1/400th scale).
const BAR_EPSILON: f32 = 0.0025;
/// How far up the window a full-scale bar reaches.
const RISE_REACH: f32 = 0.58;
const MIRROR_REACH: f32 = 0.5;
const SLOT_PX: f32 = 56.;
/// Blur-relative spacing factor: a Gaussian with sigma = `blur` merges bars
/// closer than ~1.45*sigma anyway, so spacing bars out with blur cuts GPU
/// shadow overdraw dramatically with no visible loss of detail.
const BLUR_SLOT_FACTOR: f32 = 1.45;
const MIN_BARS: usize = 8;
const MAX_BARS: usize = 28;
const RADIAL_MIN_BARS: usize = 8;
const RADIAL_MAX_BARS: usize = 14;

/// How the bars of a style are laid out behind the window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Shape {
    /// Bars rising from the bottom edge.
    Rise,
    /// Bars mirrored around a line a little under the middle (SoundCloud).
    Mirror,
    /// Glows on a ring around the centre, mirrored left and right (Gutter).
    Radial,
}

pub(crate) fn shape(style: SpectrumStyle) -> Shape {
    match style {
        SpectrumStyle::SoundCloud => Shape::Mirror,
        SpectrumStyle::Gutter => Shape::Radial,
        SpectrumStyle::Cover
        | SpectrumStyle::Silhouette
        | SpectrumStyle::Zones
        | SpectrumStyle::Analyzer
        | SpectrumStyle::Monstercat
        | SpectrumStyle::Braindance
        | SpectrumStyle::Wavetrain3D
        | SpectrumStyle::WavetrainRibbon3D
        | SpectrumStyle::WavetrainMesh3D => Shape::Rise,
    }
}

/// Adaptive bar count: keeps crisp spacing at low blur and widens the pitch
/// with blur sigma (Nyquist limit) so large blurs do not stack dozens of
/// redundant drop-shadow quads over the same pixels.
pub(crate) fn bar_count(shape: Shape, width: f32, blur: f32) -> usize {
    match shape {
        Shape::Radial => {
            let t = ((blur - 24.) / 72.).clamp(0., 1.);
            (RADIAL_MAX_BARS as f32 - t * (RADIAL_MAX_BARS - RADIAL_MIN_BARS) as f32).round()
                as usize
        }
        Shape::Rise | Shape::Mirror => {
            let slot = SLOT_PX.max(blur * BLUR_SLOT_FACTOR);
            ((width / slot).round() as usize).clamp(MIN_BARS, MAX_BARS)
        }
    }
}

/// Whether `next` differs visibly enough from `prev` to justify a redraw.
/// Two all-silent frames (`< min_level`) never differ visibly.
pub(crate) fn bars_visibly_changed(
    prev: &[f32],
    next: &[f32],
    min_level: f32,
    epsilon: f32,
) -> bool {
    let prev_any = prev.iter().any(|&v| v >= min_level);
    let next_any = next.iter().any(|&v| v >= min_level);
    if !prev_any && !next_any {
        return false;
    }
    if prev_any != next_any || prev.len() != next.len() {
        return true;
    }
    prev.iter()
        .zip(next)
        .any(|(&a, &b)| (a - b).abs() >= epsilon)
}

/// One soft shape: a rounded box (`x`, `y`, `w`, `h` in px from the window's
/// top left) that the blur spreads out, its place in the spectrum `t`
/// (0 = lows) for rainbow colouring, and its strength 0..=1.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Glow {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub t: f32,
    pub level: f32,
}

/// Lay `bars` (0..=1) out as glows over a `width` × `height` window into `out`
/// (reusing its allocation). `reach` is the blur, which the rising bars extend
/// past the bottom edge by, so their feet stay solid instead of fading at the
/// window edge.
pub(crate) fn glows_into(
    shape: Shape,
    bars: &[f32],
    width: f32,
    height: f32,
    reach: f32,
    out: &mut Vec<Glow>,
) {
    out.clear();
    let count = bars.len();
    if count == 0 || width < 1. || height < 1. {
        return;
    }
    let inv_last = if count > 1 {
        1. / (count - 1) as f32
    } else {
        0.
    };
    match shape {
        Shape::Rise | Shape::Mirror => {
            let slot = width / count as f32;
            let w = slot * 0.86;
            let inset = (slot - w) / 2.;
            let cy = height * 0.56;
            for (i, &v) in bars.iter().enumerate() {
                if v < MIN_LEVEL {
                    continue;
                }
                let x = i as f32 * slot + inset;
                let lift = v.powf(1.2);
                let (y, h) = if shape == Shape::Rise {
                    let h = lift * height * RISE_REACH;
                    (height - h, h + reach)
                } else {
                    let h = lift * height * MIRROR_REACH;
                    (cy - h / 2., h)
                };
                out.push(Glow {
                    x,
                    y,
                    w,
                    h,
                    t: i as f32 * inv_last,
                    level: v,
                });
            }
        }
        Shape::Radial => {
            let side = width.min(height);
            let (cx, cy) = (width / 2., height / 2.);
            let ring = side * 0.2;
            let density_boost = (RADIAL_MAX_BARS as f32 / count as f32).sqrt();
            let bass = bars[..count.div_ceil(6)].iter().copied().fold(0., f32::max);
            if bass >= MIN_LEVEL {
                let d = ring * (1.4 + 0.3 * bass);
                out.push(Glow {
                    x: cx - d / 2.,
                    y: cy - d / 2.,
                    w: d,
                    h: d,
                    t: 0.,
                    level: bass * 0.7,
                });
            }
            for (i, &v) in bars.iter().enumerate() {
                if v < MIN_LEVEL {
                    continue;
                }
                // bass at the top, highs at the bottom, both sides
                let angle = PI * (i as f32 + 0.5) / count as f32;
                let r = ring + v * side * 0.26;
                let d = side * (0.045 + 0.07 * v) * density_boost;
                let (sin_a, cos_a) = angle.sin_cos();
                let dy = cy - r * cos_a;
                let t = i as f32 * inv_last;
                for sign in [-1., 1.] {
                    let gx = cx + sign * r * sin_a;
                    out.push(Glow {
                        x: gx - d / 2.,
                        y: dy - d / 2.,
                        w: d,
                        h: d,
                        t,
                        level: v,
                    });
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) fn glows(shape: Shape, bars: &[f32], width: f32, height: f32, reach: f32) -> Vec<Glow> {
    let mut out = Vec::new();
    glows_into(shape, bars, width, height, reach, &mut out);
    out
}

/// A fade between hidden (0) and shown (1) along `ease_in_out`, as a pure
/// function of time so a frame can ask for its level without a ticking task.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Fade {
    from: f32,
    to: f32,
    start: Instant,
    duration: Duration,
}

impl Fade {
    pub(crate) fn new(shown: bool, now: Instant, duration: Duration) -> Self {
        let level = if shown { 1. } else { 0. };
        Self {
            from: level,
            to: level,
            start: now,
            duration,
        }
    }

    pub(crate) fn level(&self, now: Instant) -> f32 {
        if self.duration.is_zero() {
            return self.to;
        }
        let t = (now.saturating_duration_since(self.start).as_secs_f32()
            / self.duration.as_secs_f32())
        .clamp(0., 1.);
        self.from + (self.to - self.from) * ease_in_out(t)
    }

    /// Head for shown or hidden from wherever the fade is now; `instant`
    /// jumps there (reduce motion).
    pub(crate) fn set(&mut self, shown: bool, now: Instant, instant: bool) {
        let to = if shown { 1. } else { 0. };
        if to == self.to && !instant {
            return;
        }
        self.from = if instant { to } else { self.level(now) };
        self.to = to;
        self.start = now;
    }

    pub(crate) fn target(&self) -> bool {
        self.to > 0.
    }

    pub(crate) fn is_moving(&self, now: Instant) -> bool {
        self.level(now) != self.to
    }

    /// Hidden and done fading: nothing to paint, nothing to wake for.
    pub(crate) fn is_gone(&self, now: Instant) -> bool {
        !self.target() && !self.is_moving(now)
    }
}

pub struct SpectrumBackdrop {
    spectrum: Entity<SpectrumView>,
    fade: Fade,
    /// The last bars painted; kept while fading out, when the feed may already
    /// have stopped for this consumer.
    bars: Vec<f32>,
    /// Scratch buffer reused each feed frame to fold and diff bars without
    /// allocating.
    scratch: Vec<f32>,
    /// Reused glow buffer during paint (zero heap allocations per frame).
    glows: Vec<Glow>,
    /// Last measured viewport width (0 until first render).
    last_width: f32,
    last_blur: f32,
    last_style: SpectrumStyle,
    _observe: Subscription,
    _appearance_sub: Subscription,
}

impl SpectrumBackdrop {
    pub fn new(spectrum: Entity<SpectrumView>, cx: &mut Context<Self>) -> Self {
        let observe = cx.observe(&spectrum, |this: &mut Self, _, cx| {
            this.on_feed_frame(cx);
        });
        let appearance_sub = cx
            .observe_global::<crate::playlist_appearance::ActivePlaylistAppearance>(|_, cx| {
                cx.notify()
            });
        Self {
            spectrum,
            fade: Fade::new(false, Instant::now(), FADE),
            bars: Vec::new(),
            scratch: Vec::new(),
            glows: Vec::new(),
            last_width: 0.,
            last_blur: 0.,
            last_style: SpectrumStyle::default(),
            _observe: observe,
            _appearance_sub: appearance_sub,
        }
    }

    /// Current visibility weight 0..=1 along the show/hide fade, used by
    /// `MainView` to ease the chrome veil smoothly in lockstep with the layer.
    pub fn presence(&self) -> f32 {
        self.fade.level(Instant::now())
    }

    /// `MainView` asks every render; a no-op unless the answer changed. The
    /// feed is taken on show and given back at once on hide: the fade-out
    /// paints the last bars it read.
    pub fn set_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        if shown == self.fade.target() {
            return;
        }
        let now = Instant::now();
        self.fade.set(shown, now, cx.reduce_motion());
        let id = cx.entity_id();
        self.spectrum.update(cx, |spectrum, cx| {
            spectrum.set_consumer(id, shown.then_some(0.), cx);
        });
        cx.notify();
    }

    fn on_feed_frame(&mut self, cx: &mut Context<Self>) {
        if !self.fade.target() {
            return;
        }
        let width = self.last_width;
        if width < 1. {
            cx.notify();
            return;
        }
        let blur = crate::playlist_appearance::effective_spectrum(cx).backdrop_blur;
        if !self.fold_into_scratch(width, blur, cx) {
            return;
        }
        if !bars_visibly_changed(&self.bars, &self.scratch, MIN_LEVEL, BAR_EPSILON) {
            // Keep `bars` updated if all-silent length changed, without redrawing.
            if self.bars.len() != self.scratch.len() {
                std::mem::swap(&mut self.bars, &mut self.scratch);
            }
            return;
        }
        std::mem::swap(&mut self.bars, &mut self.scratch);
        self.spectrum
            .update(cx, |feed, _| feed.note_paint_requested());
        cx.notify();
    }

    fn fold_into_scratch(&mut self, width: f32, blur: f32, cx: &App) -> bool {
        let spectrum = self.spectrum.read(cx);
        if !spectrum.has_demand() {
            return false;
        }
        let style = effective_style(spectrum.style(), cx);
        let analyzer = spectrum.analyzer();
        let sh = shape(style);
        let count = bar_count(sh, width, blur);
        let range = paint::bar_range(style, spectrum.gain().db());
        paint::fold_bars_into(
            analyzer.frequencies(),
            analyzer.levels(),
            range,
            count,
            &mut self.scratch,
        );
        if sh != Shape::Radial {
            paint::monstercat_filter(&mut self.scratch, 1.5);
        }
        true
    }
}

impl Render for SpectrumBackdrop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let layer = div().absolute().top_0().left_0().size_full();
        if self.fade.is_gone(now) {
            return layer;
        }
        if self.fade.is_moving(now) {
            window.request_animation_frame();
        }
        let width = f32::from(window.viewport_size().width);
        let effective = crate::playlist_appearance::effective_spectrum(cx);
        let blur = effective.backdrop_blur;
        let presence = self.fade.level(now);
        let strength = effective.backdrop_opacity / 100. * presence;
        let spectrum = self.spectrum.read(cx);
        let style = effective_style(spectrum.style(), cx);
        let color = spectrum.color();
        let sh = shape(style);
        let width_changed = (width - self.last_width).abs() >= 1.;
        let params_changed =
            width_changed || (blur - self.last_blur).abs() >= 0.5 || style != self.last_style;
        self.last_width = width;
        self.last_blur = blur;
        self.last_style = style;
        if self.fade.target()
            && (params_changed || self.bars.is_empty())
            && self.fold_into_scratch(width, blur, cx)
        {
            std::mem::swap(&mut self.bars, &mut self.scratch);
        }
        let palette = super::palette(color, cx);
        let shape = sh;
        let feed = self.spectrum.clone();
        let painting = self.fade.target();
        let entity = cx.entity();
        layer.child(
            canvas(
                move |_, _, cx| {
                    if painting {
                        feed.update(cx, |feed, _| feed.mark_painted());
                    }
                },
                move |bounds, (), window, cx| {
                    let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                    let origin = bounds.origin;
                    entity.update(cx, |this, _| {
                        glows_into(shape, &this.bars, w, h, blur, &mut this.glows);
                        for &glow in &this.glows {
                            let tint =
                                glow_color(style, color, palette.accent, palette.signal, glow);
                            let alpha = strength * (0.4 + 0.6 * glow.level);
                            let rect = gpui::Bounds::new(
                                point(origin.x + px(glow.x), origin.y + px(glow.y)),
                                size(px(glow.w), px(glow.h)),
                            );
                            window.paint_drop_shadows(
                                rect,
                                Corners::all(px(glow.w.min(glow.h) / 2.)),
                                &[BoxShadow {
                                    color: tint.opacity(alpha),
                                    offset: point(px(0.), px(0.)),
                                    blur_radius: px(blur),
                                    spread_radius: px(0.),
                                    inset: false,
                                }],
                            );
                        }
                    });
                },
            )
            .size_full(),
        )
    }
}

fn glow_color(
    style: SpectrumStyle,
    color: SpectrumColor,
    accent: Hsla,
    signal: Hsla,
    glow: Glow,
) -> Hsla {
    match color {
        SpectrumColor::Rainbow => hue(glow.t, 1.),
        SpectrumColor::Theme if style == SpectrumStyle::SoundCloud => gpui::rgb(0xff7a1a).into(),
        // Braindance: the highs in the HUD's signal colour
        _ if style == SpectrumStyle::Braindance && glow.t > 0.5 => signal,
        _ => accent,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_style_has_a_backdrop_shape() {
        assert_eq!(shape(SpectrumStyle::SoundCloud), Shape::Mirror);
        assert_eq!(shape(SpectrumStyle::Gutter), Shape::Radial);
        assert_eq!(shape(SpectrumStyle::Monstercat), Shape::Rise);
        assert_eq!(shape(SpectrumStyle::Silhouette), Shape::Rise);
    }

    #[test]
    fn bar_count_follows_width_and_thins_out_at_high_blur() {
        assert_eq!(bar_count(Shape::Rise, 100., 36.), MIN_BARS);
        assert_eq!(bar_count(Shape::Rise, 1_120., 36.), 20);
        assert_eq!(bar_count(Shape::Mirror, 10_000., 36.), MAX_BARS);
        // At maximum blur, Nyquist spacing thins bars to avoid heavy overdraw.
        assert!(bar_count(Shape::Rise, 1_400., 96.) < bar_count(Shape::Rise, 1_400., 36.));
        assert_eq!(bar_count(Shape::Radial, 400., 24.), RADIAL_MAX_BARS);
        assert_eq!(bar_count(Shape::Radial, 400., 96.), RADIAL_MIN_BARS);
    }

    #[test]
    fn silent_and_tiny_changes_skip_redraws() {
        let quiet_a = vec![0.0, 0.01, 0.015];
        let quiet_b = vec![0.019, 0.0, 0.005];
        assert!(!bars_visibly_changed(
            &quiet_a,
            &quiet_b,
            MIN_LEVEL,
            BAR_EPSILON
        ));

        let live_a = vec![0.4, 0.5, 0.2];
        let live_near = vec![0.401, 0.501, 0.201];
        assert!(!bars_visibly_changed(
            &live_a,
            &live_near,
            MIN_LEVEL,
            BAR_EPSILON
        ));

        let live_moved = vec![0.4, 0.52, 0.2];
        assert!(bars_visibly_changed(
            &live_a,
            &live_moved,
            MIN_LEVEL,
            BAR_EPSILON
        ));

        // Transitioning between silent and visible always triggers a redraw.
        assert!(bars_visibly_changed(
            &quiet_a,
            &live_a,
            MIN_LEVEL,
            BAR_EPSILON
        ));
        assert!(bars_visibly_changed(
            &live_a,
            &quiet_a,
            MIN_LEVEL,
            BAR_EPSILON
        ));
    }

    #[test]
    fn silent_bars_paint_nothing() {
        let bars = vec![0.; 20];
        for shape in [Shape::Rise, Shape::Mirror, Shape::Radial] {
            assert!(glows(shape, &bars, 1_200., 800., 30.).is_empty());
        }
    }

    #[test]
    fn rising_bars_stand_on_the_bottom_edge_and_reach_past_it() {
        let bars = [1., 0.5, 0.];
        let out = glows(Shape::Rise, &bars, 300., 1_000., 40.);
        assert_eq!(out.len(), 2, "the silent bar is skipped");
        for glow in &out {
            assert!((glow.y + glow.h - (1_000. + 40.)).abs() < 1e-3);
            assert!(glow.x >= 0. && glow.x + glow.w <= 300.);
        }
        assert!(out[0].h > out[1].h, "louder is taller");
        assert!((out[0].y - (1_000. - 1_000. * RISE_REACH)).abs() < 1e-3);
    }

    #[test]
    fn mirrored_bars_are_centred_on_one_line() {
        let out = glows(Shape::Mirror, &[0.3, 0.9], 200., 600., 20.);
        let centre = |g: &Glow| g.y + g.h / 2.;
        assert!((centre(&out[0]) - centre(&out[1])).abs() < 1e-3);
    }

    #[test]
    fn radial_glows_mirror_left_and_right() {
        let mut bars = vec![0.; RADIAL_MAX_BARS];
        bars[4] = 0.8;
        let out = glows(Shape::Radial, &bars, 800., 600., 20.);
        assert_eq!(out.len(), 2, "one bar, both sides, no bass disc");
        let mid = |g: &Glow| g.x + g.w / 2.;
        assert!((mid(&out[0]) + mid(&out[1]) - 800.).abs() < 1e-3);
        assert!((out[0].y - out[1].y).abs() < 1e-3);
    }

    #[test]
    fn a_fade_runs_from_where_it_is_to_the_target() {
        let start = Instant::now();
        let mut fade = Fade::new(false, start, FADE);
        assert!(fade.is_gone(start));
        fade.set(true, start, false);
        assert!(fade.is_moving(start));
        assert_eq!(fade.level(start), 0.);
        let half = fade.level(start + FADE / 2);
        assert!(half > 0. && half < 1.);
        assert_eq!(fade.level(start + FADE), 1.);
        assert!(!fade.is_moving(start + FADE));

        // turned back halfway: fades out from where it was, no jump
        let mid = start + FADE / 2;
        fade.set(false, mid, false);
        assert!((fade.level(mid) - half).abs() < 1e-6);
        assert!(!fade.is_gone(mid));
        assert!(fade.is_gone(mid + FADE));
    }

    #[test]
    fn reduce_motion_jumps_instead_of_fading() {
        let start = Instant::now();
        let mut fade = Fade::new(false, start, FADE);
        fade.set(true, start, true);
        assert_eq!(fade.level(start), 1.);
        assert!(!fade.is_moving(start));
        fade.set(false, start, true);
        assert!(fade.is_gone(start));
    }

    #[test]
    fn setting_the_same_target_does_not_restart_the_fade() {
        let start = Instant::now();
        let mut fade = Fade::new(false, start, FADE);
        fade.set(true, start, false);
        let later = start + FADE / 2;
        let before = fade.level(later);
        fade.set(true, later, false);
        assert_eq!(fade.level(later), before);
    }
}
