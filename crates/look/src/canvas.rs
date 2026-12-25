//! What the painters draw on. The desktop puts it over a gpui window, the phone collects it
//! into one vertex buffer. Names and meaning follow gpui's.

use std::ops::{Add, Sub};

use crate::color::Hsla;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

pub const fn point(x: f32, y: f32) -> Point {
    Point { x, y }
}

impl Add for Point {
    type Output = Point;

    fn add(self, other: Point) -> Point {
        point(self.x + other.x, self.y + other.y)
    }
}

impl Sub for Point {
    type Output = Point;

    fn sub(self, other: Point) -> Point {
        point(self.x - other.x, self.y - other.y)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

pub const fn size(width: f32, height: f32) -> Size {
    Size { width, height }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bounds {
    pub origin: Point,
    pub size: Size,
}

impl Bounds {
    pub const fn new(origin: Point, size: Size) -> Self {
        Self { origin, size }
    }
}

/// Solid triangles that share one paint.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    pub vertices: Vec<Point>,
}

impl Path {
    /// `corners` is a guess at how many vertices will follow.
    pub fn with_capacity(corners: usize) -> Self {
        Self {
            vertices: Vec::with_capacity(corners),
        }
    }

    pub fn push_triangle(&mut self, (a, b, c): (Point, Point, Point)) {
        self.vertices.extend([a, b, c]);
    }
}

/// What fills a path: one colour, or two across the path's own bounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fill {
    Solid(Hsla),
    /// From the left edge to the right one.
    Across(Hsla, Hsla),
    /// From the top edge to the bottom one.
    Down(Hsla, Hsla),
}

impl From<Hsla> for Fill {
    fn from(color: Hsla) -> Self {
        Fill::Solid(color)
    }
}

/// The three typefaces a label can have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    Ui,
    /// The UI font, semibold.
    Name,
    Mono,
}

pub trait Canvas {
    fn path(&mut self, path: Path, fill: Fill);

    /// A rectangle, rounded by `radius`.
    fn paint_quad(&mut self, bounds: Bounds, radius: f32, color: Hsla);

    /// Paints what `draw` paints, but only inside `bounds`.
    fn clipped(&mut self, bounds: Bounds, draw: &mut dyn FnMut(&mut dyn Canvas));

    fn text_width(&mut self, text: &str, face: Face, size: f32) -> f32;

    /// One line of text from `at`, its top left, in a line box of `line_height`.
    fn paint_text(
        &mut self,
        text: &str,
        face: Face,
        size: f32,
        color: Hsla,
        at: Point,
        line_height: f32,
    );
}

impl dyn Canvas + '_ {
    pub fn paint_path(&mut self, path: Path, fill: impl Into<Fill>) {
        self.path(path, fill.into());
    }
}
