//! The bundled themes: whole files for the desktop, the few colours a phone draws with for
//! Android, and turning those into the adaptive theme.

use crate::color::{Hsla, rgb, to_oklch};
use crate::palette::CoverPalette;
use crate::scheme::{LIGHT_COVER, MIN_TINT_STRENGTH, Relight, Tint, Tinter, anchors};

/// Every theme file by name, as `gpui-component` reads them.
pub const BUNDLED: &[(&str, &str)] = &[
    ("adventure.json", include_str!("../themes/adventure.json")),
    ("alduin.json", include_str!("../themes/alduin.json")),
    ("asciinema.json", include_str!("../themes/asciinema.json")),
    ("ayu.json", include_str!("../themes/ayu.json")),
    ("catppuccin.json", include_str!("../themes/catppuccin.json")),
    (
        "cyberpunk2077.json",
        include_str!("../themes/cyberpunk2077.json"),
    ),
    ("everforest.json", include_str!("../themes/everforest.json")),
    ("fahrenheit.json", include_str!("../themes/fahrenheit.json")),
    ("flexoki.json", include_str!("../themes/flexoki.json")),
    ("gruvbox.json", include_str!("../themes/gruvbox.json")),
    ("harper.json", include_str!("../themes/harper.json")),
    ("hybrid.json", include_str!("../themes/hybrid.json")),
    ("jellybeans.json", include_str!("../themes/jellybeans.json")),
    ("kibble.json", include_str!("../themes/kibble.json")),
    (
        "macos-classic.json",
        include_str!("../themes/macos-classic.json"),
    ),
    ("matrix.json", include_str!("../themes/matrix.json")),
    (
        "mellifluous.json",
        include_str!("../themes/mellifluous.json"),
    ),
    ("molokai.json", include_str!("../themes/molokai.json")),
    (
        "monochrome-noir.json",
        include_str!("../themes/monochrome-noir.json"),
    ),
    ("solarized.json", include_str!("../themes/solarized.json")),
    ("spaceduck.json", include_str!("../themes/spaceduck.json")),
    ("tokyonight.json", include_str!("../themes/tokyonight.json")),
    ("twilight.json", include_str!("../themes/twilight.json")),
    (
        "vintage-paper.json",
        include_str!("../themes/vintage-paper.json"),
    ),
];

struct Raw {
    name: &'static str,
    dark: bool,
    /// As written in the file, in the order of `build.rs`' `KEYS`.
    colors: [Option<&'static str>; 18],
}

const RAW: &[Raw] = include!(concat!(env!("OUT_DIR"), "/themes.rs"));

/// The look without a theme: `gpui-component`'s own defaults.
const LIGHT: Colors = Colors([
    0xffffffff, 0x0a0a0aff, 0xe5e5e5ff, 0x171717ff, 0xfafafaff, 0xe5e5e5ff, 0x171717ff, 0xf5f5f5ff,
    0x737373ff, 0xf5f5f5ff, 0x171717ff, 0xbfdbfe33, 0xffffffff, 0x0a0a0aff, 0xf8f8f8ff, 0xef4444ff,
    0xef4444ff, 0x0a0a0aff,
]);
const DARK: Colors = Colors([
    0x0a0a0aff, 0xfafafaff, 0x262626ff, 0xfafafaff, 0x171717ff, 0x262626ff, 0xfafafaff, 0x262626ff,
    0xa3a3a3ff, 0x262626ff, 0xfafafaff, 0x1e40af33, 0x0a0a0aff, 0xfafafaff, 0x171717ff, 0xf87171ff,
    0xf87171ff, 0xfafafaff,
]);

struct Colors([u32; 18]);

/// The colours of one theme, resolved the way `gpui-component` fills in what a file leaves
/// out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub dark: bool,
    pub background: Hsla,
    pub foreground: Hsla,
    pub border: Hsla,
    pub primary: Hsla,
    pub on_primary: Hsla,
    pub secondary: Hsla,
    pub on_secondary: Hsla,
    pub muted: Hsla,
    pub muted_foreground: Hsla,
    pub accent: Hsla,
    pub on_accent: Hsla,
    pub list_active: Hsla,
    pub popover: Hsla,
    pub on_popover: Hsla,
    pub title_bar: Hsla,
    pub danger: Hsla,
    pub link: Hsla,
    /// The Cyberpunk themes' second colour; the primary one elsewhere.
    pub signal: Hsla,
    pub yellow: Hsla,
    pub yellow_ink: Hsla,
    /// One of the two Cyberpunk themes, which the Braindance spectrum belongs to.
    pub cyberpunk: bool,
}

/// The names of all bundled themes with whether they are dark, in the desktop's order.
pub fn names() -> impl Iterator<Item = (&'static str, bool)> {
    let mut all: Vec<_> = RAW.iter().map(|raw| (raw.name, raw.dark)).collect();
    all.sort_by_key(|(name, _)| name.to_lowercase());
    all.dedup();
    all.into_iter()
}

fn rgba(value: u32) -> Hsla {
    let mut color = rgb(value >> 8);
    color.a = (value & 0xFF) as f32 / 255.;
    color
}

/// The theme called `name`, or the plain light or dark one.
pub fn theme(name: Option<&str>, dark: bool) -> Theme {
    let raw = name.and_then(|name| RAW.iter().find(|raw| raw.name == name));
    let dark = raw.map_or(dark, |raw| raw.dark);
    let base = if dark { &DARK } else { &LIGHT };
    let own = |ix: usize| raw.and_then(|raw| raw.colors[ix]).and_then(Hsla::from_hex);
    let or_default = |ix: usize| own(ix).unwrap_or_else(|| rgba(base.0[ix]));
    let or = |ix: usize, fallback: Hsla| match raw {
        Some(_) => own(ix).unwrap_or(fallback),
        None => rgba(base.0[ix]),
    };
    let background = or_default(0);
    let foreground = or_default(1);
    let primary = or_default(3);
    let secondary = or_default(5);
    let on_primary = or(4, foreground);
    let muted = or_default(7);
    let accent = or(9, secondary);
    let popover = or(12, background);
    let mut theme = Theme {
        dark,
        background,
        foreground,
        border: or_default(2),
        primary,
        on_primary,
        secondary,
        on_secondary: or(6, foreground),
        muted,
        muted_foreground: or(8, muted.blend(foreground.opacity(0.7))),
        accent,
        on_accent: or(10, foreground),
        list_active: or(11, background.blend(primary.opacity(0.1))),
        popover,
        on_popover: or(13, foreground),
        title_bar: or(14, background),
        danger: or(15, or_default(16)),
        link: or(17, primary),
        signal: primary,
        yellow: primary,
        yellow_ink: background,
        cyberpunk: name.is_some_and(|name| name.starts_with("Cyberpunk 2077")),
    };
    theme.cyber();
    theme
}

impl Theme {
    fn cyber(&mut self) {
        let (signal, yellow, ink) = match (self.cyberpunk, self.dark) {
            (false, _) => (self.primary, self.primary, self.background),
            (true, true) => (rgb(0x00e8f2), rgb(0xfcee0a), rgb(0x14060a)),
            (true, false) => (rgb(0xc41835), rgb(0xf3e218), rgb(0x0d2024)),
        };
        (self.signal, self.yellow, self.yellow_ink) = (signal, yellow, ink);
    }

    /// The theme moved to a cover's lightness and hue, as the desktop's adaptive theme.
    pub fn adapted(&self, cover: &CoverPalette) -> Theme {
        let mut out = *self;
        let to = anchors(self.background, self.foreground, cover.l_median);
        if let Some(relight) = Relight::new(self.background, self.foreground, to) {
            for color in out.fields() {
                *color = relight.apply(*color);
            }
        }
        let tint = cover
            .accent
            .filter(|_| cover.confidence >= MIN_TINT_STRENGTH)
            .map_or(Tint::none(), |accent| Tint {
                hue: accent.h,
                strength: cover.confidence,
            });
        if let Some(tinter) = Tinter::new(out.background, out.foreground, out.primary, tint) {
            out.on_primary = tinter.on_accent(out.on_primary);
            for color in [&mut out.primary, &mut out.link] {
                *color = tinter.accent(*color);
            }
            for color in [
                &mut out.background,
                &mut out.border,
                &mut out.secondary,
                &mut out.muted,
                &mut out.accent,
                &mut out.list_active,
                &mut out.popover,
                &mut out.title_bar,
            ] {
                *color = tinter.surface(*color);
            }
            for color in [
                &mut out.foreground,
                &mut out.on_secondary,
                &mut out.muted_foreground,
                &mut out.on_accent,
                &mut out.on_popover,
            ] {
                *color = tinter.text(*color);
            }
        }
        out.dark = to_oklch(out.background).l <= LIGHT_COVER;
        out.cyber();
        out
    }

    fn fields(&mut self) -> [&mut Hsla; 17] {
        [
            &mut self.background,
            &mut self.foreground,
            &mut self.border,
            &mut self.primary,
            &mut self.on_primary,
            &mut self.secondary,
            &mut self.on_secondary,
            &mut self.muted,
            &mut self.muted_foreground,
            &mut self.accent,
            &mut self.on_accent,
            &mut self.list_active,
            &mut self.popover,
            &mut self.on_popover,
            &mut self.title_bar,
            &mut self.danger,
            &mut self.link,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Oklch;

    #[test]
    fn every_bundled_theme_reads_and_can_be_read() {
        let names: Vec<_> = names().collect();
        assert!(names.len() >= BUNDLED.len());
        for (name, dark) in names {
            let theme = theme(Some(name), !dark);
            assert_eq!(theme.dark, dark, "{name}");
            let contrast = to_oklch(theme.foreground).l - to_oklch(theme.background).l;
            assert!(contrast.abs() > 0.3, "{name}: {contrast}");
            assert_eq!(contrast > 0., dark, "{name}");
        }
    }

    #[test]
    fn an_unknown_theme_falls_back_to_the_plain_one() {
        assert_eq!(theme(Some("Nope"), true), theme(None, true));
        assert_eq!(theme(None, true).background.argb(), 0xff0a0a0a);
        assert_eq!(theme(None, false).background.argb(), 0xffffffff);
    }

    #[test]
    fn a_dark_cover_makes_a_light_theme_dark_and_takes_its_hue() {
        let cover = CoverPalette {
            l_median: 0.25,
            chroma_mass: 0.6,
            confidence: 0.9,
            accent: Some(Oklch {
                l: 0.5,
                c: 0.12,
                h: 30.,
            }),
        };
        let base = theme(Some("Gruvbox Light"), false);
        let adapted = base.adapted(&cover);
        assert!(adapted.dark);
        assert!(to_oklch(adapted.foreground).l > to_oklch(adapted.background).l + 0.4);
        assert!((to_oklch(adapted.primary).h - 30.).abs() < 8.);
        let gray = CoverPalette {
            accent: None,
            confidence: 0.,
            ..cover
        };
        assert!(to_oklch(theme(None, true).adapted(&gray).primary).c < 0.02);
    }
}
