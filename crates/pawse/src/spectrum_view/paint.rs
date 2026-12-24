//! `look`'s spectrum painters over a gpui window.

use gpui::{
    App, Background, ContentMask, Font, FontWeight, Hsla, Pixels, SharedString, TextAlign, TextRun,
    Window, fill, linear_color_stop, linear_gradient, px,
};
use look::canvas::{Canvas, Face, Fill, Path, Point};
pub use look::spectrum_paint::{
    COVER_RADIUS, Frame, Palette, bar_range, db_value, draw, fold_bars_into, hover_index,
    monstercat_filter, plot_width, point_step, readout_text, shows_readout, uses_peaks,
};

use crate::cover_skin::color::{ours, theirs};

/// Rainbow colour at `t` (0 = lows, 1 = highs): red through to violet.
pub fn hue(t: f32, alpha: f32) -> Hsla {
    theirs(look::spectrum_paint::hue(t, alpha))
}

pub fn bounds(bounds: gpui::Bounds<Pixels>) -> look::canvas::Bounds {
    look::canvas::Bounds::new(
        look::canvas::point(f32::from(bounds.origin.x), f32::from(bounds.origin.y)),
        look::canvas::size(f32::from(bounds.size.width), f32::from(bounds.size.height)),
    )
}

/// A window to paint on, with the fonts the labels use.
pub struct Surface<'a> {
    window: &'a mut Window,
    cx: &'a mut App,
    fonts: &'a Fonts,
}

pub struct Fonts {
    ui: Font,
    name: Font,
    mono: Font,
}

impl Fonts {
    pub fn new(ui: Font, mono_family: SharedString) -> Self {
        Self {
            name: Font {
                weight: FontWeight::SEMIBOLD,
                ..ui.clone()
            },
            mono: Font {
                family: mono_family,
                ..ui.clone()
            },
            ui,
        }
    }

    fn face(&self, face: Face) -> &Font {
        match face {
            Face::Ui => &self.ui,
            Face::Name => &self.name,
            Face::Mono => &self.mono,
        }
    }
}

impl<'a> Surface<'a> {
    pub fn new(window: &'a mut Window, cx: &'a mut App, fonts: &'a Fonts) -> Self {
        Self { window, cx, fonts }
    }

    fn shape(&self, text: &str, face: Face, size: f32, color: Hsla) -> gpui::ShapedLine {
        let run = TextRun {
            len: text.len(),
            font: self.fonts.face(face).clone(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        self.window
            .text_system()
            .shape_line(SharedString::from(text), px(size), &[run], None)
    }
}

impl Canvas for Surface<'_> {
    fn path(&mut self, path: Path, fill: Fill) {
        paint_path(self.window, &path, fill);
    }

    fn paint_quad(&mut self, bounds: look::canvas::Bounds, radius: f32, color: look::color::Hsla) {
        paint_quad(self.window, bounds, radius, color);
    }

    fn clipped(&mut self, bounds: look::canvas::Bounds, draw: &mut dyn FnMut(&mut dyn Canvas)) {
        let mask = ContentMask {
            bounds: to_gpui(bounds),
        };
        let (cx, fonts) = (&mut *self.cx, self.fonts);
        self.window.with_content_mask(Some(mask), |window| {
            draw(&mut Surface::new(window, cx, fonts))
        });
    }

    fn text_width(&mut self, text: &str, face: Face, size: f32) -> f32 {
        f32::from(self.shape(text, face, size, gpui::black()).width())
    }

    fn paint_text(
        &mut self,
        text: &str,
        face: Face,
        size: f32,
        color: look::color::Hsla,
        at: Point,
        line_height: f32,
    ) {
        let line = self.shape(text, face, size, theirs(color));
        let at = gpui::point(px(at.x), px(at.y));
        if let Err(e) = line.paint(
            at,
            px(line_height),
            TextAlign::Left,
            None,
            self.window,
            self.cx,
        ) {
            log::debug!("spectrum: label paint failed: {e}");
        }
    }
}

/// The part of a surface that needs no fonts.
pub struct Shapes<'a>(pub &'a mut Window);

impl Canvas for Shapes<'_> {
    fn path(&mut self, path: Path, fill: Fill) {
        paint_path(self.0, &path, fill);
    }

    fn paint_quad(&mut self, bounds: look::canvas::Bounds, radius: f32, color: look::color::Hsla) {
        paint_quad(self.0, bounds, radius, color);
    }

    fn clipped(&mut self, bounds: look::canvas::Bounds, draw: &mut dyn FnMut(&mut dyn Canvas)) {
        let mask = ContentMask {
            bounds: to_gpui(bounds),
        };
        self.0
            .with_content_mask(Some(mask), |window| draw(&mut Shapes(window)));
    }

    fn text_width(&mut self, _: &str, _: Face, _: f32) -> f32 {
        0.
    }

    fn paint_text(&mut self, _: &str, _: Face, _: f32, _: look::color::Hsla, _: Point, _: f32) {}
}

fn to_gpui(bounds: look::canvas::Bounds) -> gpui::Bounds<Pixels> {
    gpui::Bounds::new(
        gpui::point(px(bounds.origin.x), px(bounds.origin.y)),
        gpui::size(px(bounds.size.width), px(bounds.size.height)),
    )
}

fn background(fill: Fill) -> Background {
    let (angle, from, to) = match fill {
        Fill::Solid(color) => return theirs(color).into(),
        Fill::Across(from, to) => (90., from, to),
        Fill::Down(from, to) => (180., from, to),
    };
    linear_gradient(
        angle,
        linear_color_stop(theirs(from), 0.),
        linear_color_stop(theirs(to), 1.),
    )
}

fn paint_path(window: &mut Window, path: &Path, fill: Fill) {
    let Some(first) = path.vertices.first() else {
        return;
    };
    const INSIDE: gpui::Point<f32> = gpui::point(0., 1.);
    let at = |p: &Point| gpui::point(px(p.x), px(p.y));
    let mut out = gpui::Path::new(at(first));
    out.vertices.reserve(path.vertices.len());
    for [a, b, c] in path.vertices.as_chunks::<3>().0 {
        out.push_triangle((at(a), at(b), at(c)), (INSIDE, INSIDE, INSIDE));
    }
    window.paint_path(out, background(fill));
}

fn paint_quad(
    window: &mut Window,
    bounds: look::canvas::Bounds,
    radius: f32,
    color: look::color::Hsla,
) {
    window.paint_quad(fill(to_gpui(bounds), theirs(color)).corner_radii(px(radius)));
}

/// `Palette` from gpui's colours.
pub struct Colors {
    pub accent: Hsla,
    pub fg: Hsla,
    pub muted: Hsla,
    pub signal: Hsla,
    pub yellow: Hsla,
    pub yellow_ink: Hsla,
}

impl Colors {
    pub fn palette(self, is_dark: bool, rainbow: bool, themed: bool) -> Palette {
        Palette {
            accent: ours(self.accent),
            fg: ours(self.fg),
            muted: ours(self.muted),
            signal: ours(self.signal),
            yellow: ours(self.yellow),
            yellow_ink: ours(self.yellow_ink),
            is_dark,
            rainbow,
            themed,
        }
    }
}
