//! CPU fallback renderer for machines without a usable GPU: the same meshes and
//! materials with 4× multisampled edges, split into bands across all cores.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::geometry::{Mesh, Vertex};
use super::math::{Vec3, linear_to_srgb, srgb_to_linear, vec3};
use super::scene::{Mat, Material, RenderScene, View, material};
use super::shade::{Fragment, Lighting, shade};
use super::texture::CoverTexture;

const SAMPLES: [[f32; 2]; 4] = [
    [0.375, 0.125],
    [0.875, 0.375],
    [0.125, 0.625],
    [0.625, 0.875],
];
/// Rows per unit of work; small enough to balance the busy middle of the frame.
const BAND: usize = 16;
const EMPTY: u32 = u32::MAX;

#[derive(Clone, Copy)]
struct Projected {
    x: f32,
    y: f32,
    /// Reciprocal view depth: linear in screen space, larger is nearer.
    inv_w: f32,
    world: Vec3,
    normal: Vec3,
    local: Vec3,
}

/// Edge function `a·x + b·y + c`, positive inside.
type Edge = [f64; 3];

/// Screen-space triangle. Neighbours evaluate a shared edge with exactly opposite
/// coefficients, so no sample can slip between them however thin they are.
#[derive(Clone, Copy)]
struct Triangle {
    v: [u32; 3],
    edges: [Edge; 3],
    inv_area: f64,
    inv_w: Vec3,
    x: [f32; 2],
    y: [f32; 2],
    front: bool,
}

impl Triangle {
    fn new(v: [u32; 3], points: &[Projected]) -> Option<Self> {
        let [a, b, c] = v.map(|i| points[i as usize]);
        // Positive for front faces: `y` points down on screen.
        let edges = [edge(c, b), edge(a, c), edge(b, a)];
        let area = edges[0][0] * f64::from(a.x) + edges[0][1] * f64::from(a.y) + edges[0][2];
        if area.abs() < 1e-9 {
            return None;
        }
        let min = |f: fn(&Projected) -> f32| f(&a).min(f(&b)).min(f(&c));
        let max = |f: fn(&Projected) -> f32| f(&a).max(f(&b)).max(f(&c));
        Some(Self {
            v,
            edges: edges.map(|e| e.map(|k| k * area.signum())),
            inv_area: 1.0 / area.abs(),
            inv_w: vec3(a.inv_w, b.inv_w, c.inv_w),
            x: [min(|p| p.x), max(|p| p.x)],
            y: [min(|p| p.y), max(|p| p.y)],
            front: area > 0.0,
        })
    }

    #[inline]
    fn barycentric(&self, x: f32, y: f32) -> [f64; 3] {
        let (x, y) = (f64::from(x), f64::from(y));
        self.edges.map(|[a, b, c]| a * x + b * y + c)
    }

    /// Reciprocal depth at each covered sample of pixel `(x, y)`.
    #[inline]
    fn cover(&self, x: usize, y: usize) -> [Option<f32>; 4] {
        SAMPLES.map(|[sx, sy]| {
            let b = self.barycentric(x as f32 + sx, y as f32 + sy);
            let inside = b[0] >= 0.0 && b[1] >= 0.0 && b[2] >= 0.0;
            inside.then(|| self.weigh(b).dot(self.inv_w))
        })
    }

    fn weigh(&self, b: [f64; 3]) -> Vec3 {
        Vec3::from_array(b.map(|e| (e * self.inv_area) as f32))
    }

    /// Visit every pixel of the band `rows` the triangle might touch.
    fn pixels(
        &self,
        rows: std::ops::Range<usize>,
        size: usize,
        mut visit: impl FnMut(usize, usize),
    ) {
        let first = |v: f32| v.floor().max(0.0) as usize;
        let last = |v: f32, end: usize| (v.floor().max(-1.0) + 1.0).min(end as f32) as usize;
        let (x0, x1) = (first(self.x[0]), last(self.x[1], size));
        for y in first(self.y[0]).max(rows.start)..last(self.y[1], rows.end) {
            // Narrow the row to where every edge can still be positive: caps are
            // full of long diagonal slivers whose bounding box is mostly empty.
            let (mut lo, mut hi) = (x0 as f64, x1 as f64);
            for [a, b, c] in self.edges {
                let reach = b * y as f64 + c + b.max(0.0);
                if a > 0.0 {
                    lo = lo.max(-reach / a - 1.0);
                } else if a < 0.0 {
                    hi = hi.min(reach / -a + 1.0);
                }
            }
            for x in lo as usize..hi.max(0.0) as usize {
                visit(x, y);
            }
        }
    }

    /// Perspective-correct weights of the three vertices at a screen position.
    fn weights(&self, x: f32, y: f32) -> Vec3 {
        let w = self.weigh(self.barycentric(x, y)).tint(self.inv_w);
        w * (1.0 / (w.x + w.y + w.z))
    }
}

/// Built from the lower endpoint up, whichever way round it was given.
fn edge(p: Projected, q: Projected) -> Edge {
    let swap = (q.x, q.y) < (p.x, p.y);
    let (a, b) = if swap { (q, p) } else { (p, q) };
    let [ax, ay, bx, by] = [a.x, a.y, b.x, b.y].map(f64::from);
    let coefficients = [ay - by, bx - ax, ax * by - bx * ay];
    if swap {
        coefficients.map(|k| -k)
    } else {
        coefficients
    }
}

/// Everything a band needs to read.
struct Frame<'a> {
    size: usize,
    mesh: &'a Mesh,
    points: Vec<Projected>,
    opaque: Vec<Triangle>,
    glass: Vec<Triangle>,
    materials: Vec<Material>,
    lighting: Lighting<'a>,
    view: &'a View,
    accent: Vec3,
}

/// Render one frame as straight-alpha sRGB BGRA.
pub fn render(
    scene: &RenderScene,
    view: &View,
    mesh: &Mesh,
    cover: &CoverTexture,
    size: u32,
) -> Vec<u8> {
    let size = size as usize;
    let points: Vec<Projected> = mesh
        .vertices
        .iter()
        .map(|v| project(v, scene, view, size as f32))
        .collect();
    let setup = |indices: &[u32]| -> Vec<Triangle> {
        let triangles = indices.as_chunks::<3>().0.iter();
        triangles
            .filter_map(|&v| Triangle::new(v, &points))
            .collect()
    };
    let mut opaque = setup(&mesh.opaque);
    opaque.retain(|t| t.front);
    // Inner walls first, so the outer gloss lands on top of them.
    let mut glass = setup(&mesh.glass);
    glass.sort_by_key(|t| t.front);
    let rows = view.rotation.rows;
    let frame = Frame {
        size,
        mesh,
        opaque,
        glass,
        points,
        materials: Mat::ALL
            .iter()
            .map(|&m| material(m, scene.is_dark))
            .collect(),
        lighting: Lighting {
            eye: View::eye(),
            accent: Vec3::from_array(scene.accent.map(srgb_to_linear)),
            beat: scene.beat_pulse,
            axes: [
                vec3(rows[0].x, rows[1].x, rows[2].x),
                vec3(rows[0].y, rows[1].y, rows[2].y),
                vec3(rows[0].z, rows[1].z, rows[2].z),
            ],
            cover,
        },
        view,
        accent: Vec3::from_array(scene.accent),
    };

    let bands = size.div_ceil(BAND);
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(bands));
    let next = AtomicUsize::new(0);
    let mut out = vec![0; size * size * 4];
    let finished: Vec<(usize, Vec<u8>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let band = next.fetch_add(1, Ordering::Relaxed);
                        if band >= bands {
                            return done;
                        }
                        done.push((band, frame.band(band * BAND..((band + 1) * BAND).min(size))));
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect()
    });
    for (band, pixels) in finished {
        let start = band * BAND * size * 4;
        out[start..start + pixels.len()].copy_from_slice(&pixels);
    }
    out
}

fn project(v: &Vertex, scene: &RenderScene, view: &View, size: f32) -> Projected {
    let (s, c) = (-v.spin * scene.spin_angle).sin_cos();
    let turn = |x: f32, y: f32| (x * c - y * s, x * s + y * c);
    let (lx, ly) = turn(v.pos.x - v.pivot[0], v.pos.y - v.pivot[1]);
    let (nx, ny) = turn(v.normal.x, v.normal.y);
    let object = vec3(lx + v.pivot[0], ly + v.pivot[1], v.pos.z);
    let world = view.rotation.apply(object) * view.scale;
    let (at, inv_w) = View::to_canvas(world);
    Projected {
        x: at[0] * size,
        y: at[1] * size,
        inv_w,
        world,
        normal: view.rotation.apply(vec3(nx, ny, v.normal.z)),
        local: vec3(lx, ly, v.pos.z),
    }
}

impl Frame<'_> {
    fn band(&self, rows: std::ops::Range<usize>) -> Vec<u8> {
        let (size, top) = (self.size, rows.start);
        let pixels = rows.len() * size;
        let mut depth = vec![[0.0f32; 4]; pixels];
        let mut owner = vec![[EMPTY; 4]; pixels];
        let touches = |t: &Triangle| t.y[1] >= rows.start as f32 && t.y[0] < rows.end as f32;

        // Visibility first, so every covered pixel is shaded about once.
        for (id, t) in self.opaque.iter().enumerate().filter(|(_, t)| touches(t)) {
            t.pixels(rows.clone(), size, |x, y| {
                let at = (y - top) * size + x;
                for (k, near) in t.cover(x, y).into_iter().enumerate() {
                    if let Some(near) = near
                        && near > depth[at][k]
                    {
                        depth[at][k] = near;
                        owner[at][k] = id as u32;
                    }
                }
            });
        }

        let mut color = vec![[(Vec3::default(), 0.0f32); 4]; pixels];
        for (at, owners) in owner.iter().enumerate() {
            let mut pending: u8 = (0..4).filter(|&k| owners[k] != EMPTY).map(|k| 1 << k).sum();
            while pending != 0 {
                let id = owners[pending.trailing_zeros() as usize];
                let mask: u8 = (0..4).filter(|&k| owners[k] == id).map(|k| 1 << k).sum();
                let shaded =
                    self.fragment(&self.opaque[id as usize], at % size, top + at / size, mask);
                for (k, sample) in color[at].iter_mut().enumerate() {
                    if mask & (1 << k) != 0 {
                        *sample = shaded;
                    }
                }
                pending &= !mask;
            }
        }

        for t in self.glass.iter().filter(|t| touches(t)) {
            t.pixels(rows.clone(), size, |x, y| {
                let at = (y - top) * size + x;
                let mut mask = 0u8;
                for (k, near) in t.cover(x, y).into_iter().enumerate() {
                    if near.is_some_and(|near| near > depth[at][k]) {
                        mask |= 1 << k;
                    }
                }
                if mask == 0 {
                    return;
                }
                let (c, a) = self.fragment(t, x, y, mask);
                for (k, sample) in color[at].iter_mut().enumerate() {
                    if mask & (1 << k) != 0 {
                        *sample = (c + sample.0 * (1.0 - a), a + sample.1 * (1.0 - a));
                    }
                }
            });
        }

        let mut out = Vec::with_capacity(pixels * 4);
        for (at, samples) in color.iter().enumerate() {
            let mut sum = (Vec3::default(), 0.0);
            for (c, a) in samples {
                sum = (sum.0 + *c * 0.25, sum.1 + a * 0.25);
            }
            out.extend(self.composite(at % size, top + at / size, sum));
        }
        out
    }

    /// Shade `t` at the centroid of the covered samples of pixel `(x, y)`.
    fn fragment(&self, t: &Triangle, x: usize, y: usize, mask: u8) -> (Vec3, f32) {
        let (mut cx, mut cy) = (0.0, 0.0);
        for (k, [sx, sy]) in SAMPLES.into_iter().enumerate() {
            if mask & (1 << k) != 0 {
                cx += sx;
                cy += sy;
            }
        }
        let n = mask.count_ones() as f32;
        let (px, py) = (x as f32 + cx / n, y as f32 + cy / n);
        let points = t.v.map(|i| &self.points[i as usize]);
        let vertices = t.v.map(|i| &self.mesh.vertices[i as usize]);
        let mix = |w: Vec3, f: fn(&Projected) -> Vec3| {
            f(points[0]) * w.x + f(points[1]) * w.y + f(points[2]) * w.z
        };
        let flat = |w: Vec3, f: fn(&Vertex) -> f32| {
            f(vertices[0]) * w.x + f(vertices[1]) * w.y + f(vertices[2]) * w.z
        };
        let uv = |w: Vec3| [flat(w, |v| v.uv[0]), flat(w, |v| v.uv[1])];
        let here = t.weights(px, py);
        let (right, below) = (t.weights(px + 1.0, py), t.weights(px, py + 1.0));

        let local = mix(here, |p| p.local);
        let (local_x, local_y) = (mix(right, |p| p.local), mix(below, |p| p.local));
        let radius = |p: Vec3| p.x.hypot(p.y);
        let normal = mix(here, |p| p.normal);
        let bend = |w: Vec3| {
            let d = mix(w, |p| p.normal) - normal;
            d.dot(d)
        };
        let ([u, v], [ux, vx], [uy, vy]) = (uv(here), uv(right), uv(below));
        let fragment = Fragment {
            world: mix(here, |p| p.world),
            normal,
            uv: [u, v],
            local,
            ao: flat(here, |v| v.ao),
            front: t.front,
            radius_footprint: (radius(local_x) - radius(local)).abs()
                + (radius(local_y) - radius(local)).abs(),
            line_footprint: (local_x.y - local.y).abs() + (local_y.y - local.y).abs(),
            // Between the two axes: sharper than isotropic, calmer than the minor.
            uv_footprint: ((ux - u).hypot(vx - v) * (uy - u).hypot(vy - v)).sqrt(),
            variance: (0.5 * (bend(right) + bend(below))).min(0.12),
        };
        let mat = vertices[0].mat as usize;
        shade(&fragment, &self.materials[mat], &self.lighting)
    }

    /// Stack the object over the shadow and halo; mirrors `fs_composite`.
    fn composite(&self, x: usize, y: usize, (color, alpha): (Vec3, f32)) -> [u8; 4] {
        let pixel = 1.0 / self.size as f32;
        let (px, py) = ((x as f32 + 0.5) * pixel, (y as f32 + 0.5) * pixel);
        let [radius, glow] = self.view.halo;
        let d = ((px - 0.5).powi(2) + (py - 0.49).powi(2)) / (radius * radius);
        let glow = (1.0 - d.min(1.0)).powf(2.6) * glow;
        let [cy, rx, ry, dark] = self.view.shadow;
        let e = ((px - 0.5) / rx).powi(2) + ((py - cy) / ry).powi(2);
        let shade = (1.0 - e.min(1.0)).powf(1.8) * dark;

        let solid = alpha.clamp(0.0, 1.0);
        let behind = glow * (1.0 - shade);
        let total = solid + (1.0 - solid) * (shade + behind);
        let mut straight = self.accent;
        if total > 1e-4 {
            let object =
                (color * (1.0 / solid.max(1e-4))).map(|c| linear_to_srgb(c.clamp(0.0, 1.0)));
            let sum = object * solid + self.accent * (behind * (1.0 - solid));
            straight = sum * (1.0 / total);
        }
        let grid = (x as f32 * 0.067_110_56 + y as f32 * 0.005_837_15).fract();
        let dither = (52.982_918 * grid).fract() - 0.5;
        let quantize = |v: f32, on: bool| {
            let noise = if on { dither } else { 0.0 };
            (v.clamp(0.0, 1.0) * 255.0 + noise + 0.5).clamp(0.0, 255.0) as u8
        };
        let textured = solid >= 0.002;
        [
            quantize(straight.z, textured),
            quantize(straight.y, textured),
            quantize(straight.x, textured),
            quantize(total, (0.002..=0.998).contains(&total)),
        ]
    }
}
