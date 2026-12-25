//! The painters' canvas: everything becomes coloured triangles for one `drawVertices` call,
//! and labels to put on top.
//!
//! Android fills triangles without smoothing their edges, so every outer edge gets a rim one
//! pixel wide that fades to nothing.

use look::canvas::{Bounds, Canvas, Face, Fill, Path, Point, point};
use look::color::Hsla;

use crate::rows::SEPARATOR;

pub const RECORD: char = '\u{1e}';
/// Widths of the characters from space to `~` in the three faces, at size 1.
pub const GLYPHS: usize = 95;
pub const FACES: usize = 3;
const CORNER_STEPS: usize = 5;

#[derive(Default)]
pub struct Mesh {
    density: f32,
    /// x and y of every corner, in pixels.
    pub corners: Vec<f32>,
    pub colors: Vec<i32>,
    pub labels: String,
    clip: Option<Bounds>,
    pub glyphs: Vec<f32>,
    edges: Vec<([i32; 4], usize)>,
}

fn face_code(face: Face) -> usize {
    match face {
        Face::Ui => 0,
        Face::Name => 1,
        Face::Mono => 2,
    }
}

/// Cut a convex outline down to one side of a line.
fn cut(shape: &[Point], inside: impl Fn(Point) -> f32) -> Vec<Point> {
    let mut out = Vec::with_capacity(shape.len() + 1);
    for (i, &a) in shape.iter().enumerate() {
        let b = shape[(i + 1) % shape.len()];
        let (da, db) = (inside(a), inside(b));
        if da >= 0. {
            out.push(a);
        }
        if (da >= 0.) != (db >= 0.) {
            let t = da / (da - db);
            out.push(point(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t));
        }
    }
    out
}

impl Mesh {
    /// Start a new picture; the buffers are kept.
    pub fn clear(&mut self, density: f32) {
        self.density = density;
        self.corners.clear();
        self.colors.clear();
        self.labels.clear();
        self.clip = None;
    }

    fn corner(&mut self, at: Point, color: u32) {
        self.corners.push(at.x * self.density);
        self.corners.push(at.y * self.density);
        self.colors.push(color as i32);
    }

    fn triangle(&mut self, corners: [Point; 3], colors: [u32; 3]) {
        for (at, color) in corners.into_iter().zip(colors) {
            self.corner(at, color);
        }
    }

    fn clipped_path(&self, path: Path) -> Path {
        let Some(clip) = self.clip else {
            return path;
        };
        let (left, top) = (clip.origin.x, clip.origin.y);
        let (right, bottom) = (left + clip.size.width, top + clip.size.height);
        let mut out = Path::with_capacity(path.vertices.len());
        for corners in path.vertices.as_chunks::<3>().0 {
            let inside = |p: &Point| p.x >= left && p.x <= right && p.y >= top && p.y <= bottom;
            if corners.iter().all(inside) {
                out.push_triangle((corners[0], corners[1], corners[2]));
                continue;
            }
            let shape = cut(corners, |p| p.x - left);
            let shape = cut(&shape, |p| right - p.x);
            let shape = cut(&shape, |p| p.y - top);
            let shape = cut(&shape, |p| bottom - p.y);
            for i in 2..shape.len() {
                out.push_triangle((shape[0], shape[i - 1], shape[i]));
            }
        }
        out
    }

    /// The edges only one triangle has are the outline.
    fn soften(&mut self, vertices: &[Point], color: impl Fn(Point) -> Hsla) {
        const GRID: f32 = 64.;
        let snap = |p: Point| [(p.x * GRID).round() as i32, (p.y * GRID).round() as i32];
        let mut edges = std::mem::take(&mut self.edges);
        edges.clear();
        for first in (0..vertices.len()).step_by(3) {
            for side in 0..3 {
                let a = snap(vertices[first + side]);
                let b = snap(vertices[first + (side + 1) % 3]);
                if a != b {
                    let (low, high) = if a < b { (a, b) } else { (b, a) };
                    edges.push(([low[0], low[1], high[0], high[1]], first + side));
                }
            }
        }
        edges.sort_unstable();
        let rim = 1. / self.density.max(0.5);
        for (i, &(edge, at)) in edges.iter().enumerate() {
            let twin = |j: usize| edges.get(j).is_some_and(|(other, _)| *other == edge);
            if (i > 0 && twin(i - 1)) || twin(i + 1) {
                continue;
            }
            let (first, side) = (at / 3 * 3, at % 3);
            let a = vertices[at];
            let b = vertices[first + (side + 1) % 3];
            let c = vertices[first + (side + 2) % 3];
            let along = b - a;
            let length = along.x.hypot(along.y);
            if length <= 0. {
                continue;
            }
            let mut out = point(-along.y / length * rim, along.x / length * rim);
            if (c.x - a.x) * out.x + (c.y - a.y) * out.y > 0. {
                out = point(-out.x, -out.y);
            }
            let (ca, cb) = (color(a), color(b));
            let (na, nb) = (ca.opacity(0.).argb(), cb.opacity(0.).argb());
            let (ca, cb) = (ca.argb(), cb.argb());
            self.triangle([a, b, b + out], [ca, cb, nb]);
            self.triangle([a, b + out, a + out], [ca, nb, na]);
        }
        self.edges = edges;
    }
}

impl Canvas for Mesh {
    fn path(&mut self, path: Path, fill: Fill) {
        let path = self.clipped_path(path);
        let vertices = path.vertices;
        let Some(&first) = vertices.first() else {
            return;
        };
        let (mut low, mut high) = (first, first);
        for p in &vertices {
            low = point(low.x.min(p.x), low.y.min(p.y));
            high = point(high.x.max(p.x), high.y.max(p.y));
        }
        let mixed = |from: Hsla, to: Hsla, t: f32| look::scheme::mixed(from, to, t.clamp(0., 1.));
        let color = |p: Point| match fill {
            Fill::Solid(color) => color,
            Fill::Across(from, to) => mixed(from, to, (p.x - low.x) / (high.x - low.x).max(0.001)),
            Fill::Down(from, to) => mixed(from, to, (p.y - low.y) / (high.y - low.y).max(0.001)),
        };
        for &p in &vertices {
            self.corner(p, color(p).argb());
        }
        self.soften(&vertices, color);
    }

    fn paint_quad(&mut self, bounds: Bounds, radius: f32, color: Hsla) {
        let (w, h) = (bounds.size.width, bounds.size.height);
        if w <= 0. || h <= 0. {
            return;
        }
        let (x, y) = (bounds.origin.x, bounds.origin.y);
        let radius = radius.min(w / 2.).min(h / 2.);
        let mut outline = Vec::new();
        let steps = if radius < 0.5 { 0 } else { CORNER_STEPS };
        for (corner, (cx, cy)) in [
            (x + w - radius, y + radius),
            (x + w - radius, y + h - radius),
            (x + radius, y + h - radius),
            (x + radius, y + radius),
        ]
        .into_iter()
        .enumerate()
        {
            for step in 0..=steps {
                let part = if steps == 0 {
                    0.5
                } else {
                    step as f32 / steps as f32
                };
                let angle = (corner as f32 - 1. + part) * std::f32::consts::FRAC_PI_2;
                let reach = if steps == 0 { radius * 1.414 } else { radius };
                outline.push(point(cx + angle.cos() * reach, cy + angle.sin() * reach));
            }
        }
        let mut path = Path::with_capacity(outline.len() * 3);
        for i in 2..outline.len() {
            path.push_triangle((outline[0], outline[i - 1], outline[i]));
        }
        self.path(path, Fill::Solid(color));
    }

    fn clipped(&mut self, bounds: Bounds, draw: &mut dyn FnMut(&mut dyn Canvas)) {
        let outer = self.clip.replace(bounds);
        draw(self);
        self.clip = outer;
    }

    fn text_width(&mut self, text: &str, face: Face, size: f32) -> f32 {
        let widths = self
            .glyphs
            .get(face_code(face) * GLYPHS..)
            .unwrap_or_default();
        text.chars()
            .map(|c| {
                let at = (c as usize).wrapping_sub(' ' as usize);
                // The few signs beyond ASCII are about as wide as a digit.
                let at = if at < GLYPHS {
                    at
                } else {
                    '0' as usize - ' ' as usize
                };
                widths.get(at).copied().unwrap_or(0.6) * size
            })
            .sum()
    }

    fn paint_text(
        &mut self,
        text: &str,
        face: Face,
        size: f32,
        color: Hsla,
        at: Point,
        line_height: f32,
    ) {
        use std::fmt::Write;
        let s = SEPARATOR;
        let _ = write!(
            self.labels,
            "{}{s}{}{s}{}{s}{}{s}{}{s}{text}{RECORD}",
            face_code(face),
            size * self.density,
            color.argb() as i32,
            at.x * self.density,
            (at.y + line_height / 2.) * self.density,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use look::canvas::size;
    use look::color::WHITE;

    fn drawn(draw: impl FnOnce(&mut Mesh)) -> Mesh {
        let mut mesh = Mesh::default();
        mesh.clear(2.);
        draw(&mut mesh);
        assert_eq!(mesh.corners.len(), mesh.colors.len() * 2);
        assert_eq!(mesh.colors.len() % 3, 0);
        mesh
    }

    #[test]
    fn a_square_is_two_triangles_with_a_soft_rim_around_the_outside() {
        let square = Bounds::new(point(1., 1.), size(10., 10.));
        let mesh = drawn(|mesh| mesh.paint_quad(square, 0., WHITE));
        // Two triangles, and two more for each of the four sides but none for the diagonal.
        assert_eq!(mesh.colors.len(), 3 * (2 + 8));
        let xs = mesh.corners.iter().step_by(2);
        assert_eq!(xs.clone().fold(f32::MAX, |a, &b| a.min(b)), 1.);
        assert_eq!(xs.fold(0f32, |a, &b| a.max(b)), 23.);
    }

    #[test]
    fn nothing_leaves_a_clip() {
        let mesh = drawn(|mesh| {
            let clip = Bounds::new(point(0., 0.), size(5., 5.));
            mesh.clipped(clip, &mut |canvas| {
                canvas.paint_quad(Bounds::new(point(2., 2.), size(50., 50.)), 4., WHITE);
            });
        });
        assert!(!mesh.colors.is_empty());
        // One pixel of rim is allowed.
        assert!(mesh.corners.iter().all(|&at| at <= 11.01));
    }

    #[test]
    fn labels_are_measured_and_listed() {
        let mesh = drawn(|mesh| {
            mesh.glyphs = vec![0.5; GLYPHS * FACES];
            assert_eq!(mesh.text_width("ab−", Face::Mono, 10.), 15.);
            mesh.paint_text("ab", Face::Mono, 10., WHITE, point(1., 2.), 12.);
        });
        assert_eq!(
            mesh.labels,
            "2\u{1f}20\u{1f}-1\u{1f}2\u{1f}16\u{1f}ab\u{1e}"
        );
    }
}
