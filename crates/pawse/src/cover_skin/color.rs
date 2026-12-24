//! `look::color` in gpui's colour type.

use gpui::Hsla;
pub use look::color::Oklch;

pub fn ours(color: Hsla) -> look::color::Hsla {
    look::color::hsla(color.h, color.s, color.l, color.a)
}

pub fn theirs(color: look::color::Hsla) -> Hsla {
    Hsla {
        h: color.h,
        s: color.s,
        l: color.l,
        a: color.a,
    }
}

pub fn to_hsla(color: Oklch, alpha: f32) -> Hsla {
    theirs(look::color::to_hsla(color, alpha))
}

pub fn to_oklch(color: Hsla) -> Oklch {
    look::color::to_oklch(ours(color))
}
