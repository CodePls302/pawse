//! Solid-modelling toolkit behind the 3D song art meshes: rounded contours with
//! analytic normals, polygon-with-holes triangulation, bevelled plates with real
//! pockets and through-holes, and lathed solids.
//!
//! Every surface is emitted counter-clockwise when seen from outside, so both
//! renderers can cull back faces and the unit tests can prove the solids closed.

use std::f32::consts::{FRAC_PI_2, TAU};

use super::math::{Vec3, vec3};
use super::scene::Mat;

const BEVEL_STEPS: usize = 5;
/// Adjacent lathe segments closer than this angle share a smooth normal.
const LATHE_CREASE_COS: f32 = 0.64;

#[derive(Clone, Copy, Debug)]
pub struct Vertex {
    pub pos: Vec3,
    pub normal: Vec3,
    pub uv: [f32; 2],
    /// Centre the vertex spins around, and the reference point of radial materials.
    pub pivot: [f32; 2],
    /// Multiple of the scene spin angle applied around `pivot`.
    pub spin: f32,
    /// Baked ambient occlusion, `1.0` fully open.
    pub ao: f32,
    pub mat: Mat,
}

/// Indexed triangle mesh, split into a depth-writing and a translucent part.
#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub opaque: Vec<u32>,
    pub glass: Vec<u32>,
    /// Extremal points, enough to bound the projected silhouette of any pose.
    pub hull: Vec<Vec3>,
}

impl Mesh {
    /// Collect the support points of a spiral of directions.
    pub fn compute_hull(&mut self) {
        const DIRECTIONS: usize = 160;
        let golden = TAU * 0.381_966;
        let mut picked = Vec::new();
        for i in 0..DIRECTIONS {
            let y = 1.0 - 2.0 * (i as f32 + 0.5) / DIRECTIONS as f32;
            let r = (1.0 - y * y).sqrt();
            let (s, c) = (golden * i as f32).sin_cos();
            let dir = vec3(r * c, y, r * s);
            let best = (0..self.vertices.len()).max_by(|&a, &b| {
                let (a, b) = (self.vertices[a].pos, self.vertices[b].pos);
                a.dot(dir).total_cmp(&b.dot(dir))
            });
            if let Some(ix) = best
                && !picked.contains(&ix)
            {
                picked.push(ix);
            }
        }
        self.hull = picked.into_iter().map(|i| self.vertices[i].pos).collect();
    }
}

// ---- Contours ---------------------------------------------------------------

/// Outline point with its outward normal.
#[derive(Clone, Copy, Debug)]
pub struct EdgePoint {
    pub p: [f32; 2],
    pub n: [f32; 2],
}

/// Closed counter-clockwise outline.
pub type Contour = Vec<EdgePoint>;

/// Polygon whose every `(x, y, radius)` corner (convex or concave) is an arc.
pub fn rounded_poly(corners: &[(f32, f32, f32)], steps: usize) -> Contour {
    let count = corners.len();
    let mut out = Vec::with_capacity(count * (steps + 1));
    for i in 0..count {
        let (px, py, r) = corners[i];
        let (ax, ay, _) = corners[(i + count - 1) % count];
        let (bx, by, _) = corners[(i + 1) % count];
        let d0 = unit(px - ax, py - ay);
        let d1 = unit(bx - px, by - py);
        let turn = (d0[0] * d1[1] - d0[1] * d1[0]).atan2(d0[0] * d1[0] + d0[1] * d1[1]);
        let n0 = [d0[1], -d0[0]];
        // Convex corners curve around a centre inside the solid, concave outside.
        let side = if turn >= 0.0 { 1.0 } else { -1.0 };
        let tangent = r * (turn.abs() * 0.5).tan();
        let start = [px - d0[0] * tangent, py - d0[1] * tangent];
        let centre = [start[0] - n0[0] * r * side, start[1] - n0[1] * r * side];
        for k in 0..=steps {
            let (s, c) = (turn * k as f32 / steps as f32).sin_cos();
            let n = [n0[0] * c - n0[1] * s, n0[0] * s + n0[1] * c];
            out.push(EdgePoint {
                p: [centre[0] + n[0] * r * side, centre[1] + n[1] * r * side],
                n,
            });
        }
    }
    out
}

pub fn rounded_rect(x0: f32, y0: f32, x1: f32, y1: f32, r: f32, steps: usize) -> Contour {
    rounded_poly(&[(x0, y0, r), (x1, y0, r), (x1, y1, r), (x0, y1, r)], steps)
}

pub fn circle(cx: f32, cy: f32, r: f32, segments: usize) -> Contour {
    (0..segments)
        .map(|i| {
            let (s, c) = (TAU * i as f32 / segments as f32).sin_cos();
            EdgePoint {
                p: [cx + c * r, cy + s * r],
                n: [c, s],
            }
        })
        .collect()
}

fn mirrored(contour: &Contour) -> Contour {
    contour
        .iter()
        .rev()
        .map(|e| EdgePoint {
            p: [-e.p[0], e.p[1]],
            n: [-e.n[0], e.n[1]],
        })
        .collect()
}

/// The contour's points pushed `d` along their normals.
fn offset(contour: &Contour, d: f32) -> Vec<[f32; 2]> {
    contour
        .iter()
        .map(|e| [e.p[0] + e.n[0] * d, e.p[1] + e.n[1] * d])
        .collect()
}

fn unit(x: f32, y: f32) -> [f32; 2] {
    let len = x.hypot(y).max(1e-9);
    [x / len, y / len]
}

// ---- Triangulation ----------------------------------------------------------

type Poly = Vec<(u32, [f64; 2])>;

fn cross(o: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}

fn inside(p: [f64; 2], a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> bool {
    cross(a, b, p) >= 0.0 && cross(b, c, p) >= 0.0 && cross(c, a, p) >= 0.0
}

/// Ear-clip counter-clockwise `rings[0]` minus the counter-clockwise holes in
/// `rings[1..]`. Indices address the concatenated rings, and every input edge
/// survives, so caps stay watertight against the walls built on the same rings.
pub fn triangulate(rings: &[Vec<[f32; 2]>]) -> Vec<[u32; 3]> {
    let mut base = 0u32;
    let mut loops: Vec<Poly> = Vec::with_capacity(rings.len());
    for (i, ring) in rings.iter().enumerate() {
        let mut poly: Poly = ring
            .iter()
            .enumerate()
            .map(|(k, p)| (base + k as u32, [f64::from(p[0]), f64::from(p[1])]))
            .collect();
        if i > 0 {
            poly.reverse();
        }
        base += ring.len() as u32;
        loops.push(poly);
    }
    let mut loops = loops.into_iter();
    let Some(mut poly) = loops.next() else {
        return Vec::new();
    };
    let mut holes: Vec<Poly> = loops.collect();
    let right = |h: &Poly| h.iter().map(|v| v.1[0]).fold(f64::MIN, f64::max);
    holes.sort_by(|a, b| right(b).total_cmp(&right(a)));
    for hole in holes {
        bridge(&mut poly, &hole);
    }
    clip_ears(poly)
}

/// Splice `hole` into `poly` through a zero-width channel to a visible vertex.
fn bridge(poly: &mut Poly, hole: &Poly) {
    let start = (0..hole.len())
        .max_by(|&a, &b| hole[a].1[0].total_cmp(&hole[b].1[0]))
        .unwrap_or(0);
    let m = hole[start].1;
    let n = poly.len();
    let mut hit: Option<(f64, usize)> = None;
    for i in 0..n {
        let (a, b) = (poly[i].1, poly[(i + 1) % n].1);
        if a[1] <= m[1] && b[1] >= m[1] && a[1] < b[1] {
            let x = a[0] + (m[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
            if x >= m[0] && hit.is_none_or(|(best, _)| x < best) {
                hit = Some((x, if a[0] > b[0] { i } else { (i + 1) % n }));
            }
        }
    }
    let Some((x, mut target)) = hit else {
        return;
    };
    let tip = [x, m[1]];
    let corner = poly[target].1;
    let sees = |i: usize| {
        let (prev, v, next) = (poly[(i + n - 1) % n].1, poly[i].1, poly[(i + 1) % n].1);
        if cross(prev, v, next) >= 0.0 {
            cross(v, next, m) >= 0.0 && cross(prev, v, m) >= 0.0
        } else {
            cross(v, next, m) >= 0.0 || cross(prev, v, m) >= 0.0
        }
    };
    let mut best = f64::MAX;
    for (i, &(_, p)) in poly.iter().enumerate() {
        let (a, b, c) = if corner[1] >= m[1] {
            (m, tip, corner)
        } else {
            (m, corner, tip)
        };
        if p[0] < m[0] || !inside(p, a, b, c) || !sees(i) {
            continue;
        }
        let (dx, dy) = (p[0] - m[0], (p[1] - m[1]).abs());
        let score = dy.atan2(dx) + 1e-3 * dx.hypot(dy);
        if score < best {
            best = score;
            target = i;
        }
    }
    let mut spliced = Vec::with_capacity(hole.len() + 2);
    spliced.extend((0..=hole.len()).map(|k| hole[(start + k) % hole.len()]));
    spliced.push(poly[target]);
    poly.splice(target + 1..target + 1, spliced);
}

fn clip_ears(mut poly: Poly) -> Vec<[u32; 3]> {
    let mut tris = Vec::with_capacity(poly.len());
    let mut at = 0;
    let mut stalled = 0;
    while poly.len() > 3 {
        let n = poly.len();
        let i = at % n;
        let (a, b, c) = (poly[(i + n - 1) % n], poly[i], poly[(i + 1) % n]);
        let area = cross(a.1, b.1, c.1);
        let is_ear = area > 1e-13
            && (0..n).all(|k| {
                let p = poly[k].1;
                if p == a.1 || p == b.1 || p == c.1 || !inside(p, a.1, b.1, c.1) {
                    return true;
                }
                // Only reflex vertices can poke into a candidate ear.
                cross(poly[(k + n - 1) % n].1, p, poly[(k + 1) % n].1) > 0.0
            });
        // Nothing left but degenerate corners: drop one rather than spin forever.
        if is_ear || stalled > n {
            if area > 0.0 {
                tris.push([a.0, b.0, c.0]);
            }
            poly.remove(i);
            stalled = 0;
            // Skip ahead so triangles spread out instead of fanning from one point.
            at = i + 1;
        } else {
            stalled += 1;
            at = i + 1;
        }
    }
    if let [a, b, c] = poly[..] {
        tris.push([a.0, b.0, c.0]);
    }
    tris
}

// ---- Builder ----------------------------------------------------------------

/// Right-handed placement of a sub-model.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub origin: Vec3,
    pub x: Vec3,
    pub y: Vec3,
    pub z: Vec3,
}

impl Frame {
    pub const IDENTITY: Self = Self {
        origin: Vec3::splat(0.0),
        x: Vec3::X,
        y: Vec3::Y,
        z: Vec3::Z,
    };

    /// Local `+z` faces `z`, with `y` up.
    pub fn facing(origin: Vec3, y: Vec3, z: Vec3) -> Self {
        Self {
            origin,
            x: y.cross(z),
            y,
            z,
        }
    }

    /// The same solid seen from behind: `x` and `z` mirrored.
    pub fn flipped(self) -> Self {
        Self {
            x: -self.x,
            z: -self.z,
            ..self
        }
    }

    fn direction(&self, v: Vec3) -> Vec3 {
        self.x * v.x + self.y * v.y + self.z * v.z
    }

    fn point(&self, v: Vec3) -> Vec3 {
        self.origin + self.direction(v)
    }

    /// `inner` expressed in this frame's parent space.
    fn then(&self, inner: Self) -> Self {
        Self {
            origin: self.point(inner.origin),
            x: self.direction(inner.x),
            y: self.direction(inner.y),
            z: self.direction(inner.z),
        }
    }
}

/// Planar texture mapping: the rectangle that spans `uv` `0..=1`.
#[derive(Clone, Copy, Debug)]
pub struct UvRect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl UvRect {
    pub const UNIT: Self = Self {
        x0: -1.0,
        y0: -1.0,
        x1: 1.0,
        y1: 1.0,
    };

    /// Undistorted square artwork covering the whole rectangle, centre-cropped.
    pub fn cover(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        let half = (x1 - x0).max(y1 - y0) * 0.5;
        let (cx, cy) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
        Self {
            x0: cx - half,
            y0: cy - half,
            x1: cx + half,
            y1: cy + half,
        }
    }

    fn map(&self, x: f32, y: f32) -> [f32; 2] {
        [
            (x - self.x0) / (self.x1 - self.x0),
            (self.y1 - y) / (self.y1 - self.y0),
        ]
    }
}

/// Point of a wall cross-section: offset along the contour normal, height, and
/// the surface normal as (contour, height) components.
#[derive(Clone, Copy, Debug)]
struct WallPoint {
    offset: f32,
    z: f32,
    normal: [f32; 2],
    ao: f32,
}

/// A blind recess cut into a plate face.
#[derive(Clone, Debug)]
pub struct Pocket {
    pub contour: Contour,
    pub depth: f32,
    pub bevel: f32,
    pub wall: Mat,
    pub floor: Mat,
    pub uv: UvRect,
    pub floor_ao: f32,
    /// Deeper pockets cut into this one's floor.
    pub inner: Vec<Pocket>,
}

impl Pocket {
    pub fn new(contour: Contour, depth: f32, bevel: f32, wall: Mat, floor: Mat) -> Self {
        Self {
            contour,
            depth,
            bevel,
            wall,
            floor,
            uv: UvRect::UNIT,
            floor_ao: 0.8,
            inner: Vec::new(),
        }
    }

    pub fn floor_ao(mut self, ao: f32) -> Self {
        self.floor_ao = ao;
        self
    }
}

/// Extruded outline between `z0` and `z1` with rounded edges.
#[derive(Clone, Debug)]
pub struct Plate {
    pub outline: Contour,
    pub z0: f32,
    pub z1: f32,
    pub bevel: f32,
    pub side: Mat,
    pub front: Mat,
    pub back: Mat,
    pub uv: UvRect,
    /// Pockets in the front face; those in the back face use mirrored `x`.
    pub front_pockets: Vec<Pocket>,
    pub back_pockets: Vec<Pocket>,
    pub holes: Vec<Contour>,
    /// Depth of a parting-line groove around the middle of the side wall.
    pub seam: f32,
}

impl Plate {
    pub fn new(outline: Contour, z0: f32, z1: f32, bevel: f32, mat: Mat) -> Self {
        Self {
            outline,
            z0,
            z1,
            bevel,
            side: mat,
            front: mat,
            back: mat,
            uv: UvRect::UNIT,
            front_pockets: Vec::new(),
            back_pockets: Vec::new(),
            holes: Vec::new(),
            seam: 0.0,
        }
    }
}

pub struct Builder {
    mesh: Mesh,
    frame: Frame,
    /// Object-space pivot, whatever frame is active.
    pivot: [f32; 2],
    spin: f32,
}

impl Default for Builder {
    fn default() -> Self {
        Self {
            mesh: Mesh::default(),
            frame: Frame::IDENTITY,
            pivot: [0.0; 2],
            spin: 0.0,
        }
    }
}

impl Builder {
    pub fn finish(mut self) -> Mesh {
        self.mesh.compute_hull();
        self.mesh
    }

    /// Run `build` with its geometry placed by `frame`, relative to the current one.
    pub fn within(&mut self, frame: Frame, build: impl FnOnce(&mut Self)) {
        let outer = self.frame;
        self.frame = outer.then(frame);
        build(self);
        self.frame = outer;
    }

    /// Run `build` with its geometry spinning `rate` times the scene spin.
    pub fn spinning(&mut self, pivot: [f32; 2], rate: f32, build: impl FnOnce(&mut Self)) {
        let outer = (self.pivot, self.spin);
        let centre = self.frame.point(vec3(pivot[0], pivot[1], 0.0));
        (self.pivot, self.spin) = ([centre.x, centre.y], rate);
        build(self);
        (self.pivot, self.spin) = outer;
    }

    fn vertex(&mut self, pos: Vec3, normal: Vec3, uv: [f32; 2], ao: f32, mat: Mat) -> u32 {
        let frame = self.frame;
        self.mesh.vertices.push(Vertex {
            pos: frame.point(pos),
            normal: frame.direction(normal).normalize(),
            uv,
            pivot: self.pivot,
            spin: self.spin,
            ao,
            mat,
        });
        self.mesh.vertices.len() as u32 - 1
    }

    fn triangle(&mut self, tri: [u32; 3]) {
        let mat = self.mesh.vertices[tri[0] as usize].mat;
        if mat.is_glass() {
            self.mesh.glass.extend(tri);
        } else {
            self.mesh.opaque.extend(tri);
        }
    }

    fn quad(&mut self, a: u32, b: u32, c: u32, d: u32) {
        self.triangle([a, b, c]);
        self.triangle([a, c, d]);
    }

    /// Sweep `profile` along `contour`. The surface faces `tangent × profile`.
    fn wall(&mut self, contour: &Contour, profile: &[WallPoint], mat: Mat, uv: UvRect) {
        let base = self.mesh.vertices.len() as u32;
        for w in profile {
            for e in contour {
                let (x, y) = (e.p[0] + e.n[0] * w.offset, e.p[1] + e.n[1] * w.offset);
                self.vertex(
                    vec3(x, y, w.z),
                    vec3(e.n[0] * w.normal[0], e.n[1] * w.normal[0], w.normal[1]),
                    uv.map(x, y),
                    w.ao,
                    mat,
                );
            }
        }
        let n = contour.len() as u32;
        for k in 0..profile.len() as u32 - 1 {
            for i in 0..n {
                let j = (i + 1) % n;
                let (lo, hi) = (base + k * n, base + (k + 1) * n);
                self.quad(lo + i, lo + j, hi + j, hi + i);
            }
        }
    }

    /// Flat `+z` face bounded by `rings[0]` and pierced by the other rings.
    fn cap(&mut self, rings: &[Vec<[f32; 2]>], z: f32, mat: Mat, uv: UvRect, ao: f32) {
        let base = self.mesh.vertices.len() as u32;
        for p in rings.iter().flatten() {
            self.vertex(vec3(p[0], p[1], z), Vec3::Z, uv.map(p[0], p[1]), ao, mat);
        }
        for t in triangulate(rings) {
            self.triangle(t.map(|i| base + i));
        }
    }

    fn pocket(&mut self, pocket: &Pocket, z: f32) {
        let floor = z - pocket.depth;
        let mut profile = mouth(pocket.bevel, z);
        profile.push(WallPoint {
            offset: 0.0,
            z: floor,
            normal: [-1.0, 0.0],
            ao: pocket.floor_ao * 0.6,
        });
        self.wall(&pocket.contour, &profile, pocket.wall, pocket.uv);
        let mut rings = vec![offset(&pocket.contour, 0.0)];
        for inner in &pocket.inner {
            rings.push(offset(&inner.contour, inner.bevel));
            self.pocket(inner, floor);
        }
        self.cap(&rings, floor, pocket.floor, pocket.uv, pocket.floor_ao);
    }

    fn face(&mut self, plate: &Plate, back: bool) {
        let (z, mat, pockets) = if back {
            (-plate.z0, plate.back, &plate.back_pockets)
        } else {
            (plate.z1, plate.front, &plate.front_pockets)
        };
        let side = |c: &Contour| if back { mirrored(c) } else { c.clone() };
        let mut rings = vec![offset(&side(&plate.outline), -plate.bevel)];
        for pocket in pockets {
            rings.push(offset(&pocket.contour, pocket.bevel));
            self.pocket(pocket, z);
        }
        for hole in &plate.holes {
            rings.push(offset(&side(hole), plate.bevel));
        }
        self.cap(&rings, z, mat, plate.uv, 1.0);
    }

    pub fn plate(&mut self, plate: &Plate) {
        let (z0, z1, b) = (plate.z0, plate.z1, plate.bevel);
        let wall = |offset: f32, z: f32, normal: [f32; 2]| WallPoint {
            offset,
            z,
            normal,
            ao: 1.0,
        };
        let mut lower = Vec::new();
        for k in 0..=BEVEL_STEPS {
            let (s, c) = (FRAC_PI_2 * (1.0 - k as f32 / BEVEL_STEPS as f32)).sin_cos();
            lower.push(wall(-b * (1.0 - c), z0 + b - b * s, [c, -s]));
        }
        let mut upper: Vec<_> = lower
            .iter()
            .rev()
            .map(|w| wall(w.offset, z0 + z1 - w.z, [w.normal[0], -w.normal[1]]))
            .collect();
        if plate.seam > 0.0 {
            let (mid, d) = ((z0 + z1) * 0.5, plate.seam);
            let slope = std::f32::consts::FRAC_1_SQRT_2;
            lower.push(wall(0.0, mid - d, [1.0, 0.0]));
            upper.insert(0, wall(0.0, mid + d, [1.0, 0.0]));
            let groove = |offset: f32, z: f32, nz: f32| WallPoint {
                offset,
                z,
                normal: [slope, nz],
                ao: if offset < 0.0 { 0.35 } else { 0.9 },
            };
            let floor = [groove(0.0, mid - d, slope), groove(-d, mid, slope)];
            let roof = [groove(-d, mid, -slope), groove(0.0, mid + d, -slope)];
            for part in [&lower[..], &floor, &roof, &upper] {
                self.wall(&plate.outline, part, plate.side, plate.uv);
            }
        } else {
            lower.append(&mut upper);
            self.wall(&plate.outline, &lower, plate.side, plate.uv);
        }
        for hole in &plate.holes {
            let mut profile = mouth(b, z1);
            profile.extend(mouth(b, -z0).into_iter().rev().map(|w| WallPoint {
                z: -w.z,
                normal: [w.normal[0], -w.normal[1]],
                ..w
            }));
            self.wall(hole, &profile, plate.side, plate.uv);
        }
        self.face(plate, false);
        self.within(Frame::IDENTITY.flipped(), |b| b.face(plate, true));
    }

    /// Revolve a closed `(radius, z)` cross-section around `centre`. Walk it from
    /// the outer rim inwards across the front, down the bore, and back outwards,
    /// naming the material of the segment that starts at each point.
    pub fn lathe(
        &mut self,
        centre: [f32; 2],
        profile: &[(f32, f32, Mat)],
        uv_radius: f32,
        segments: usize,
    ) {
        let count = profile.len();
        let edge = |i: usize| {
            let (a, b) = (profile[i % count], profile[(i + 1) % count]);
            let (dr, dz) = (b.0 - a.0, b.1 - a.1);
            (unit(dz, -dr), dr.hypot(dz))
        };
        // Length-weighted so long flats stay flat next to tight edge rounding.
        let smooth = |own: ([f32; 2], f32), other: ([f32; 2], f32)| {
            if own.0[0] * other.0[0] + own.0[1] * other.0[1] < LATHE_CREASE_COS {
                own.0
            } else {
                unit(
                    own.0[0] * own.1 + other.0[0] * other.1,
                    own.0[1] * own.1 + other.0[1] * other.1,
                )
            }
        };
        for i in 0..count {
            let (a, b) = (profile[i], profile[(i + 1) % count]);
            let own = edge(i);
            let ends = [
                (a, smooth(own, edge(i + count - 1))),
                (b, smooth(own, edge(i + 1))),
            ];
            let mirror = if own.0[1] < 0.0 { -1.0 } else { 1.0 };
            let base = self.mesh.vertices.len() as u32;
            for ((r, z, _), n) in ends {
                for k in 0..segments {
                    let (s, c) = (TAU * k as f32 / segments as f32).sin_cos();
                    let uv = [
                        0.5 + 0.5 * c * r / uv_radius * mirror,
                        0.5 - 0.5 * s * r / uv_radius,
                    ];
                    self.vertex(
                        vec3(centre[0] + c * r, centre[1] + s * r, z),
                        vec3(c * n[0], s * n[0], n[1]),
                        uv,
                        1.0,
                        a.2,
                    );
                }
            }
            let n = segments as u32;
            for k in 0..n {
                let j = (k + 1) % n;
                self.quad(base + k, base + j, base + n + j, base + n + k);
            }
        }
    }

    /// Cube with filleted edges whose six faces each carry `pocket`.
    pub fn rounded_cube(&mut self, half: f32, radius: f32, mat: Mat, pocket: &Pocket) {
        const STEPS: usize = 8;
        let flat = half - radius;
        let mut grid = Vec::with_capacity(STEPS * 2 + 2);
        for k in 0..=STEPS {
            let a = std::f32::consts::FRAC_PI_4 * (1.0 - k as f32 / STEPS as f32);
            grid.push(-flat - radius * a.tan());
        }
        grid.extend((0..=STEPS).rev().map(|k| -grid[k]).collect::<Vec<_>>());
        let side = grid.len() as u32;
        for (up, out) in [
            (Vec3::Y, Vec3::Z),
            (Vec3::Y, -Vec3::Z),
            (Vec3::Y, Vec3::X),
            (Vec3::Y, -Vec3::X),
            (-Vec3::Z, Vec3::Y),
            (Vec3::Z, -Vec3::Y),
        ] {
            self.within(Frame::facing(Vec3::default(), up, out), |b| {
                let base = b.mesh.vertices.len() as u32;
                for &y in &grid {
                    for &x in &grid {
                        let core = vec3(x.clamp(-flat, flat), y.clamp(-flat, flat), flat);
                        let n = (vec3(x, y, half) - core).normalize();
                        b.vertex(core + n * radius, n, [0.5, 0.5], 1.0, mat);
                    }
                }
                let middle = STEPS as u32;
                for j in 0..side - 1 {
                    for i in 0..side - 1 {
                        if (i, j) == (middle, middle) {
                            continue;
                        }
                        let a = base + j * side + i;
                        b.quad(a, a + 1, a + side + 1, a + side);
                    }
                }
                let f = flat;
                let frame = vec![[-f, -f], [f, -f], [f, f], [-f, f]];
                let mouth = offset(&pocket.contour, pocket.bevel);
                b.cap(&[frame, mouth], half, mat, UvRect::UNIT, 1.0);
                b.pocket(pocket, half);
            });
        }
    }

    /// Bar of `count` rounded ribs running along `x`, repeated along `y`.
    pub fn ribs(&mut self, x: [f32; 2], y: [f32; 2], z: [f32; 2], count: usize, mat: Mat) {
        const PER_RIB: usize = 14;
        let rows = count * PER_RIB;
        let pitch = (y[1] - y[0]) / count as f32;
        let shape = |t: f32| {
            let phase = (t * TAU).cos();
            let lift = 0.5 - 0.5 * phase;
            let slope = 0.5 * (t * TAU).sin() * TAU / pitch;
            (
                z[0] + (z[1] - z[0]) * lift,
                -(z[1] - z[0]) * slope,
                0.45 + 0.55 * lift,
            )
        };
        let base = self.mesh.vertices.len() as u32;
        for k in 0..=rows {
            let t = (k % PER_RIB) as f32 / PER_RIB as f32;
            let (height, slope, ao) = shape(t);
            let py = y[0] + pitch * k as f32 / PER_RIB as f32;
            for (px, side) in [(x[0], -1.0), (x[1], 1.0)] {
                self.vertex(
                    vec3(px, py, height),
                    vec3(0.0, slope, 1.0),
                    [0.5; 2],
                    ao,
                    mat,
                );
                for depth in [height, 0.0] {
                    self.vertex(vec3(px, py, depth), vec3(side, 0.0, 0.0), [0.5; 2], ao, mat);
                }
            }
        }
        for k in 0..rows as u32 {
            let (a, b) = (base + k * 6, base + k * 6 + 6);
            self.quad(a, a + 3, b + 3, b);
            self.quad(a + 2, a + 1, b + 1, b + 2);
            self.quad(a + 4, a + 5, b + 5, b + 4);
        }
        for (k, up) in [(0u32, -1.0), (rows as u32, 1.0)] {
            let py = y[0] + pitch * k as f32 / PER_RIB as f32;
            let n = vec3(0.0, up, 0.0);
            let v = [(x[0], 0.0), (x[1], 0.0), (x[1], z[0]), (x[0], z[0])]
                .map(|(px, pz)| self.vertex(vec3(px, py, pz), n, [0.5; 2], 0.6, mat));
            if up < 0.0 {
                self.quad(v[0], v[1], v[2], v[3]);
            } else {
                self.quad(v[3], v[2], v[1], v[0]);
            }
        }
    }
}

/// Rounded lip of an opening at height `z`, from the face down into the bore.
fn mouth(bevel: f32, z: f32) -> Vec<WallPoint> {
    (0..=BEVEL_STEPS)
        .map(|k| {
            let (s, c) = (FRAC_PI_2 * k as f32 / BEVEL_STEPS as f32).sin_cos();
            WallPoint {
                offset: bevel * (1.0 - s),
                z: z - bevel * (1.0 - c),
                normal: [-s, c],
                ao: 1.0,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(rings: &[Vec<[f32; 2]>]) -> f64 {
        let points: Vec<_> = rings.iter().flatten().copied().collect();
        triangulate(rings)
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| points[i as usize].map(f64::from));
                let twice = cross(a, b, c);
                assert!(twice >= 0.0, "clockwise triangle");
                twice * 0.5
            })
            .sum()
    }

    #[test]
    fn triangulation_covers_exactly_the_outline_minus_its_holes() {
        let square = offset(&rounded_rect(-1.0, -1.0, 1.0, 1.0, 1e-4, 1), 0.0);
        let hole = |x: f32, y: f32| offset(&rounded_rect(x, y, x + 0.2, y + 0.3, 1e-5, 1), 0.0);
        assert!((area(std::slice::from_ref(&square)) - 4.0).abs() < 1e-5);
        let rings = [
            square,
            hole(-0.8, 0.1),
            hole(0.2, 0.1),
            hole(0.2, -0.6),
            hole(-0.3, -0.2),
        ];
        assert!((area(&rings) - (4.0 - 4.0 * 0.06)).abs() < 1e-5);
    }

    #[test]
    fn rounded_corners_have_unit_normals_on_convex_and_concave_turns() {
        let l_shape = rounded_poly(
            &[
                (0.0, 0.0, 0.1),
                (2.0, 0.0, 0.1),
                (2.0, 1.0, 0.1),
                (1.0, 1.0, 0.1),
                (1.0, 2.0, 0.1),
                (0.0, 2.0, 0.1),
            ],
            8,
        );
        for e in &l_shape {
            assert!((e.n[0].hypot(e.n[1]) - 1.0).abs() < 1e-5);
        }
        // Five convex corners lose (1 - π/4)r², the concave one gains it.
        let expected = 3.0 - 4.0 * (1.0 - std::f64::consts::FRAC_PI_4) * 0.01;
        assert!((area(&[offset(&l_shape, 0.0)]) - expected).abs() < 1e-3);
    }
}
