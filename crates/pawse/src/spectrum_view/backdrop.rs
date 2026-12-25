//! The spectrum behind the whole window: the feed's curve folded into soft
//! bars, each painted as one gpui drop shadow (an analytic Gaussian, so the
//! blur costs no render pass and no texture), dimmed, under every surface.

use std::time::{Duration, Instant};

use gpui::{
    App, BoxShadow, Context, Corners, Entity, IntoElement, ParentElement, Render, Styled,
    Subscription, Window, canvas, div, ease_in_out, point, px, size,
};
use look::backdrop::{
    BAR_EPSILON, Glow, MIN_LEVEL, Shape, bar_count, bars_visibly_changed, glow_color, glows_into,
    shape,
};

use super::paint;
use super::{SpectrumView, effective_style};
use crate::cover_skin::color::theirs;
use crate::settings_store::SpectrumStyle;

const FADE: Duration = Duration::from_millis(280);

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
                                    color: theirs(tint.opacity(alpha)),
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

#[cfg(test)]
mod tests {
    use super::*;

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
