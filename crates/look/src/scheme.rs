//! The adaptive theme: a theme's own colours, moved to the lightness and the hue of the
//! cover that is playing. Works one colour at a time, so each app brings its own set.

use crate::color::{Hsla, Oklch, to_hsla, to_oklch};

pub const LIGHT_COVER: f32 = 0.62;

pub const MIN_TINT_STRENGTH: f32 = 0.15;

const NEUTRAL_CHROMA: f32 = 0.02;

const DARK_BACKGROUND: (f32, f32) = (0.12, 0.27);

const LIGHT_BACKGROUND: (f32, f32) = (0.93, 0.99);

pub const MIN_SPAN: f32 = 0.5;

const MIN_BASE_SPAN: f32 = 0.05;

const FOREGROUND_LIMIT: (f32, f32) = (0.08, 0.97);

const LIGHTNESS_LIMIT: (f32, f32) = (0.02, 0.995);

const SURFACE_CHROMA_DARK: f32 = 0.022;

const SURFACE_CHROMA_LIGHT: f32 = 0.012;

const TEXT_CHROMA_DARK: f32 = 0.032;

const TEXT_CHROMA_LIGHT: f32 = 0.022;

const RATIO_LIMIT: (f32, f32) = (0.6, 1.8);

const FLAT_CHROMA: f32 = 0.004;

const CHROMA_DIP: f32 = 0.5;

pub const ACCENT_DARK: (f32, f32) = (0.78, 0.13);

const ACCENT_LIGHT: (f32, f32) = (0.52, 0.15);

const ACCENT_LIMIT: (f32, f32) = (0.25, 0.92);

const MAX_ACCENT_CHROMA: f32 = 0.2;

const ON_ACCENT_SPLIT: f32 = 0.55;

const ON_ACCENT_DARK: f32 = 0.22;

const ON_ACCENT_LIGHT: f32 = 0.98;

const ON_ACCENT_CHROMA: f32 = 0.02;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tint {
    pub hue: f32,
    pub strength: f32,
}

impl Tint {
    pub fn none() -> Self {
        Self {
            hue: 0.,
            strength: 0.,
        }
    }

    pub fn faded(self) -> Self {
        Self {
            hue: self.hue,
            strength: 0.,
        }
    }
}

pub fn mixed(from: Hsla, to: Hsla, t: f32) -> Hsla {
    let (start, end) = (to_oklch(from), to_oklch(to));
    let (start_radians, end_radians) = (start.h.to_radians(), end.h.to_radians());
    let (start_a, start_b) = (start.c * start_radians.cos(), start.c * start_radians.sin());
    let (end_a, end_b) = (end.c * end_radians.cos(), end.c * end_radians.sin());
    let a = start_a + (end_a - start_a) * t;
    let b = start_b + (end_b - start_b) * t;
    to_hsla(
        Oklch {
            l: start.l + (end.l - start.l) * t,
            c: (a * a + b * b).sqrt(),
            h: b.atan2(a).to_degrees().rem_euclid(360.),
        },
        from.a + (to.a - from.a) * t,
    )
}

pub fn anchors(background: Hsla, foreground: Hsla, cover_l: f32) -> (f32, f32) {
    let background = to_oklch(background).l;
    let foreground = to_oklch(foreground).l;
    let span = (foreground - background).abs().max(MIN_SPAN);
    if cover_l < LIGHT_COVER {
        let t = (cover_l / LIGHT_COVER).clamp(0., 1.);
        let bg = DARK_BACKGROUND.0 + (DARK_BACKGROUND.1 - DARK_BACKGROUND.0) * t;
        (bg, (bg + span).min(FOREGROUND_LIMIT.1))
    } else {
        let t = ((cover_l - LIGHT_COVER) / (1. - LIGHT_COVER)).clamp(0., 1.);
        let bg = LIGHT_BACKGROUND.0 + (LIGHT_BACKGROUND.1 - LIGHT_BACKGROUND.0) * t;
        (bg, (bg - span).max(FOREGROUND_LIMIT.0))
    }
}

fn accent_tint(color: Hsla, hue: f32, anchor: Oklch, target: (f32, f32)) -> Hsla {
    let base = to_oklch(color);
    if base.c < NEUTRAL_CHROMA {
        return color;
    }
    let chroma = if anchor.c > NEUTRAL_CHROMA {
        target.1 * (base.c / anchor.c)
    } else {
        target.1
    };
    to_hsla(
        Oklch {
            l: (target.0 + base.l - anchor.l).clamp(ACCENT_LIMIT.0, ACCENT_LIMIT.1),
            c: chroma.min(MAX_ACCENT_CHROMA),
            h: hue,
        },
        color.a,
    )
}

fn on_accent(color: Hsla, hue: f32, accent_l: f32) -> Hsla {
    to_hsla(
        Oklch {
            l: if accent_l > ON_ACCENT_SPLIT {
                ON_ACCENT_DARK
            } else {
                ON_ACCENT_LIGHT
            },
            c: ON_ACCENT_CHROMA,
            h: hue,
        },
        color.a,
    )
}

fn blend(color: Hsla, hue: f32, strength: f32, target: f32, anchor: f32) -> Hsla {
    let base = to_oklch(color);
    let goal = if anchor < NEUTRAL_CHROMA {
        target
    } else {
        target * (base.c / anchor).clamp(RATIO_LIMIT.0, RATIO_LIMIT.1)
    };
    let mut delta = (hue - base.h).rem_euclid(360.);
    if delta > 180. {
        delta -= 360.;
    }
    let carried = (base.c / FLAT_CHROMA).clamp(0., 1.);
    let rotation = strength + (1. - strength) * (1. - carried);
    let travel = delta.abs() / 180. * carried;
    let dip = 1. - CHROMA_DIP * travel * (std::f32::consts::PI * strength).sin().max(0.);
    to_hsla(
        Oklch {
            l: base.l,
            c: (base.c + (goal - base.c) * strength) * dip,
            h: (base.h + delta * rotation).rem_euclid(360.),
        },
        color.a,
    )
}

/// Moves the colours of a theme from its own background and foreground lightness to the
/// `anchors` a cover asks for.
#[derive(Clone, Copy, Debug)]
pub struct Relight {
    from: f32,
    span: f32,
    to: (f32, f32),
}

impl Relight {
    /// `None` when the theme's background and foreground are too close to tell apart.
    pub fn new(background: Hsla, foreground: Hsla, to: (f32, f32)) -> Option<Self> {
        let from = to_oklch(background).l;
        let span = to_oklch(foreground).l - from;
        (span.abs() >= MIN_BASE_SPAN).then_some(Self { from, span, to })
    }

    pub fn apply(&self, color: Hsla) -> Hsla {
        let source = to_oklch(color);
        let t = (source.l - self.from) / self.span;
        let (bg, fg) = self.to;
        to_hsla(
            Oklch {
                l: (bg + (fg - bg) * t).clamp(LIGHTNESS_LIMIT.0, LIGHTNESS_LIMIT.1),
                c: source.c,
                h: source.h,
            },
            color.a,
        )
    }
}

/// Turns the colours of a theme towards a cover's hue, each by the part it plays.
#[derive(Clone, Copy, Debug)]
pub struct Tinter {
    tint: Tint,
    surface: (f32, f32),
    text: (f32, f32),
    accent: (f32, f32),
    primary: Oklch,
}

impl Tinter {
    /// `None` when there is nothing to turn towards.
    pub fn new(background: Hsla, foreground: Hsla, primary: Hsla, tint: Tint) -> Option<Self> {
        if tint.strength <= 0. {
            return None;
        }
        let light = to_oklch(background).l > LIGHT_COVER;
        let (surface, text) = if light {
            (SURFACE_CHROMA_LIGHT, TEXT_CHROMA_LIGHT)
        } else {
            (SURFACE_CHROMA_DARK, TEXT_CHROMA_DARK)
        };
        Some(Self {
            tint,
            surface: (surface, to_oklch(background).c),
            text: (text, to_oklch(foreground).c),
            accent: if light { ACCENT_LIGHT } else { ACCENT_DARK },
            primary: to_oklch(primary),
        })
    }

    pub fn accent(&self, color: Hsla) -> Hsla {
        accent_tint(color, self.tint.hue, self.primary, self.accent)
    }

    pub fn on_accent(&self, color: Hsla) -> Hsla {
        on_accent(color, self.tint.hue, self.accent.0)
    }

    pub fn surface(&self, color: Hsla) -> Hsla {
        blend(
            color,
            self.tint.hue,
            self.tint.strength,
            self.surface.0,
            self.surface.1,
        )
    }

    pub fn text(&self, color: Hsla) -> Hsla {
        blend(
            color,
            self.tint.hue,
            self.tint.strength,
            self.text.0,
            self.text.1,
        )
    }
}
