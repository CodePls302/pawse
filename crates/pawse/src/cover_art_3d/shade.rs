//! CPU counterpart of the shading in `art3d.wgsl`, used when no GPU is available.
//! Function for function and constant for constant the same studio; change both.

use std::f32::consts::{PI, TAU};

use super::math::{Vec3, lerp, smoothstep, vec3};
use super::scene::{Kind, Material};
use super::texture::CoverTexture;

/// Interpolated surface attributes of one pixel with their screen-space spread.
pub struct Fragment {
    pub world: Vec3,
    pub normal: Vec3,
    pub uv: [f32; 2],
    pub local: Vec3,
    pub ao: f32,
    pub front: bool,
    pub radius_footprint: f32,
    pub line_footprint: f32,
    pub uv_footprint: f32,
    pub variance: f32,
}

/// Frame-wide shading inputs.
pub struct Lighting<'a> {
    pub eye: Vec3,
    /// Linear accent colour.
    pub accent: Vec3,
    pub beat: f32,
    /// World direction of object `x`, `y` and `z`.
    pub axes: [Vec3; 3],
    pub cover: &'a CoverTexture,
}

struct Light {
    direction: Vec3,
    color: Vec3,
}

/// Key softbox, side strip, top fill and back rim.
const LIGHTS: [Light; 4] = [
    Light {
        direction: vec3(-0.4983, 0.5980, 0.6279),
        color: vec3(2.6, 2.522, 2.418),
    },
    Light {
        direction: vec3(0.8165, 0.1633, 0.5538),
        color: vec3(0.99, 1.045, 1.1),
    },
    Light {
        direction: vec3(0.1961, 0.9806, 0.0),
        color: vec3(0.9, 0.9, 0.9),
    },
    Light {
        direction: vec3(0.3522, 0.4528, -0.8191),
        color: vec3(1.288, 1.344, 1.4),
    },
];

fn softbox(r: Vec3, d: Vec3, half: [f32; 2], tilt: f32, blur: f32) -> f32 {
    let facing = r.dot(d);
    if facing <= 0.02 {
        return 0.0;
    }
    let side = Vec3::Y.cross(d).normalize();
    let up = d.cross(side);
    let (x, y) = (r.dot(side) / facing, r.dot(up) / facing);
    let soft = 0.05 + blur * 1.1;
    let axis = |p: f32, half: f32| {
        let edge = 1.0 - smoothstep(half - soft.min(half), half + soft, p.abs());
        edge * half / (half + blur * 0.8)
    };
    axis(x + y * tilt, half[0]) * axis(y - x * tilt, half[1])
}

fn studio(r: Vec3, roughness: f32, metallic: f32) -> Vec3 {
    let blur = roughness * roughness * 1.6 + roughness * 0.15;
    let mut c = vec3(0.035, 0.037, 0.042)
        .lerp(vec3(0.16, 0.165, 0.18), smoothstep(-0.75, 0.15, r.y))
        .lerp(vec3(0.34, 0.35, 0.37), smoothstep(0.05, 1.0, r.y));
    c = c * lerp(1.0 - 0.75 * smoothstep(0.55, 0.95, r.z), 1.9, metallic);
    let key = softbox(r, LIGHTS[0].direction, [0.36, 0.25], 0.35, blur);
    let strip = softbox(r, LIGHTS[1].direction, [0.10, 0.85], 0.10, blur);
    let rim = softbox(r, LIGHTS[3].direction, [0.55, 0.22], 0.0, blur);
    c + vec3(1.0, 0.97, 0.93) * (2.3 * key)
        + vec3(0.90, 0.95, 1.0) * (2.0 * strip)
        + vec3(0.92, 0.96, 1.0) * (1.8 * rim)
}

fn glare(r: Vec3) -> f32 {
    let x = r.x * 0.8944 + r.y * 0.4472 + 0.50;
    let wide = smoothstep(-0.006, 0.006, x) * (1.0 - smoothstep(0.0, 0.24, x));
    let y = x - 1.02;
    let thin = smoothstep(-0.006, 0.006, y) * (1.0 - smoothstep(0.0, 0.16, y));
    (wide + thin * 0.8) * smoothstep(0.1, 0.5, r.z)
}

fn irradiance(n: Vec3) -> Vec3 {
    let sky = vec3(0.42, 0.42, 0.44).lerp(vec3(0.68, 0.68, 0.69), n.y * 0.5 + 0.5);
    let key = (n.dot(LIGHTS[0].direction) * 0.85 + 0.15).max(0.0);
    let side = n.dot(LIGHTS[1].direction).max(0.0);
    let rim = n.dot(LIGHTS[3].direction).max(0.0);
    sky + vec3(0.46, 0.45, 0.435) * key
        + vec3(0.20, 0.205, 0.21) * side
        + vec3(0.20, 0.21, 0.22) * rim
}

fn environment_brdf(f0: Vec3, roughness: f32, nov: f32) -> Vec3 {
    let (x, y) = (1.0 - roughness, 0.0425 - 0.0275 * roughness);
    let (z, w) = (1.04 - 0.572 * roughness, 0.022 * roughness - 0.04);
    let a = (x * x).min((-9.28 * nov).exp2()) * x + y;
    f0 * (-1.04 * a + z) + Vec3::splat(1.04 * a + w)
}

struct Surface {
    n: Vec3,
    v: Vec3,
    t: Vec3,
    base: Vec3,
    metallic: f32,
    rough_t: f32,
    rough_b: f32,
    coat: f32,
    ao: f32,
    sheen: f32,
    peak: f32,
    mirror: f32,
}

fn ggx(s: &Surface, l: Vec3, f0: Vec3, a_t: f32, a_b: f32) -> Vec3 {
    let nol = s.n.dot(l);
    if nol <= 0.0 {
        return Vec3::default();
    }
    let nov = s.n.dot(s.v).max(0.02);
    let h = (l + s.v).normalize();
    let b = s.n.cross(s.t);
    let (x, y, z) = (s.t.dot(h) / a_t, b.dot(h) / a_b, s.n.dot(h));
    let q = x * x + y * y + z * z;
    let d = 1.0 / (PI * a_t * a_b * q * q);
    let k = (a_t * a_b).sqrt() * 0.5;
    let vis = 0.25 / ((nol * (1.0 - k) + k) * (nov * (1.0 - k) + k));
    let lobe = d * vis * nol;
    let f = (1.0 - h.dot(s.v).clamp(0.0, 1.0)).powi(5);
    f0.lerp(Vec3::splat(1.0), f) * (lobe / (1.0 + lobe / s.peak))
}

fn hash(x: f32) -> f32 {
    let s = (x * 0.1031).rem_euclid(1.0);
    let t = s * (s + 33.33);
    (t * (t + t)).rem_euclid(1.0)
}

fn streaks(x: f32, frequency: f32, footprint: f32) -> f32 {
    let fade = 1.0 - smoothstep(0.25, 0.8, footprint * frequency);
    if fade <= 0.0 {
        return 0.0;
    }
    let p = x * frequency;
    let i = p.floor();
    let f = p - i;
    (lerp(hash(i), hash(i + 1.0), f * f * (3.0 - 2.0 * f)) * 2.0 - 1.0) * fade
}

fn track_gaps(r: f32, footprint: f32) -> f32 {
    const HALF_WIDTH: f32 = 0.0028;
    let aa = footprint.max(1e-5);
    [0.768, 0.689, 0.602, 0.531, 0.447]
        .iter()
        .map(|at| {
            ((HALF_WIDTH - (r - at).abs()) / aa + 0.5).clamp(0.0, 1.0)
                * (2.0 * HALF_WIDTH / aa).min(1.0)
        })
        .sum()
}

fn spectrum(nm: f32) -> Vec3 {
    let x = (nm - 400.0) / 300.0;
    if !(0.0..=1.0).contains(&x) {
        return Vec3::default();
    }
    let bump = |x: f32| (1.0 - x * x).max(0.0);
    vec3(
        bump(3.55 * (x - 0.70)) + 0.35 * bump(6.0 * (x - 0.06)),
        bump(3.2 * (x - 0.48)),
        bump(3.6 * (x - 0.20)),
    )
}

fn diffraction(t: Vec3, radial: Vec3, v: Vec3, n: Vec3) -> Vec3 {
    LIGHTS.iter().fold(Vec3::default(), |sum, light| {
        let across = t.dot(light.direction + v);
        let path = (radial.dot(light.direction) + radial.dot(v)).abs() * 1600.0;
        let glow = (-across * across * 14.0).exp() * smoothstep(0.0, 0.2, n.dot(light.direction));
        let hue = spectrum(path) + spectrum(path * 0.5) * 0.7 + spectrum(path / 3.0) * 0.4;
        sum + (hue * glow).tint(light.color)
    })
}

fn tone_map(c: Vec3) -> Vec3 {
    const KNEE: f32 = 0.72;
    c.map(|c| {
        if c > KNEE {
            KNEE + (1.0 - KNEE) * (1.0 - (-(c - KNEE) / (1.0 - KNEE)).exp())
        } else {
            c
        }
    })
}

fn reflect(v: Vec3, n: Vec3) -> Vec3 {
    n * (2.0 * n.dot(v)) - v
}

fn light_surface(s: &Surface, variance: f32) -> Vec3 {
    let nov = s.n.dot(s.v).max(0.02);
    let r = reflect(s.v, s.n);
    let f0 = Vec3::splat(0.04).lerp(s.base, s.metallic);
    let widen = |rough: f32| (rough.powi(4) + variance).sqrt().min(1.0);
    let (rough_t, rough_b) = (widen(s.rough_t), widen(s.rough_b));
    let blended = (rough_t * rough_b).sqrt().sqrt();
    let open = lerp(1.0, s.ao, 0.8);

    let mut c = s.base.tint(irradiance(s.n)) * ((1.0 - s.metallic) * s.ao);
    c = c + studio(r, blended, s.metallic).tint(environment_brdf(f0, blended, nov))
        * (open * s.mirror);
    let share = smoothstep(0.1, 0.45, blended) * s.sheen * open;
    for light in &LIGHTS {
        let lobe = ggx(s, light.direction, f0, rough_t.max(0.02), rough_b.max(0.02));
        c = c + lobe.tint(light.color) * share;
    }
    if s.coat > 0.0 {
        let f = (0.04 + 0.96 * (1.0 - nov).powi(5)) * s.coat;
        let gloss = (0.0001 + variance).sqrt().min(1.0);
        let shine = studio(r, gloss.sqrt(), 0.0) + Vec3::splat(glare(r) * 1.3);
        c = c * (1.0 - f) + shine * (f * open);
    }
    c
}

fn tangent_on(n: Vec3, direction: Vec3) -> Vec3 {
    let t = direction - n * n.dot(direction);
    if t.length() < 1e-4 {
        n.cross(Vec3::splat(0.5774)).normalize()
    } else {
        t.normalize()
    }
}

/// Premultiplied linear colour of one fragment.
pub fn shade(f: &Fragment, m: &Material, scene: &Lighting) -> (Vec3, f32) {
    let mut n = f.normal.normalize();
    if !f.front {
        n = -n;
    }
    let v = (scene.eye - f.world).normalize();
    if m.kind == Kind::Glass {
        return glass(f, m, n, v, scene);
    }
    let radius = f.local.x.hypot(f.local.y);
    let footprint = f.radius_footprint;
    let around = tangent_on(n, scene.axes[0] * -f.local.y + scene.axes[1] * f.local.x);
    let mut s = Surface {
        n,
        v,
        t: around,
        base: m.base,
        metallic: m.metallic,
        rough_t: m.roughness,
        rough_b: m.roughness,
        coat: m.coat,
        ao: f.ao,
        sheen: lerp(0.5, 0.85, m.metallic),
        peak: lerp(1.0, 0.30, m.metallic),
        mirror: lerp(1.0, 0.8, m.metallic),
    };
    let mut extra = Vec3::default();
    match m.kind {
        Kind::Solid | Kind::Glass => {}
        Kind::Cover => s.base = m.base.tint(scene.cover.sample(f.uv, f.uv_footprint)),
        Kind::Groove => {
            let gap = track_gaps(radius, footprint).min(1.0);
            let loud = streaks(radius, 38.0, footprint) * 0.5
                + streaks(radius, 110.0, footprint) * 0.35
                + streaks(radius, 270.0, footprint) * 0.3;
            const PITCH: f32 = 0.0078;
            let visible = 1.0 - smoothstep(0.22, 0.55, footprint / PITCH);
            let wave = (radius / PITCH * TAU).sin() * 0.16 * visible * (1.0 - gap);
            s.n = (n + around.cross(n) * wave).normalize();
            s.sheen = 1.1;
            s.peak = 0.85;
            s.mirror = 0.35;
            s.rough_t = 0.28;
            s.rough_b = lerp(0.66 + loud * 0.10, 0.34, gap);
            s.base = m.base * (1.0 + loud * 0.35 + gap * 0.9);
        }
        Kind::Disc => {
            s.rough_t = 0.18;
            s.rough_b = 0.42;
            s.peak = 0.10;
            s.mirror = 0.65;
            extra = diffraction(around, around.cross(n), v, n) * 0.42 + m.base * 0.12;
        }
        Kind::BrushedLinear => {
            let grain = streaks(f.local.y, 420.0, f.line_footprint)
                + streaks(f.local.y + 7.3, 160.0, f.line_footprint) * 0.6;
            s.t = tangent_on(n, scene.axes[0]);
            s.rough_t = m.roughness * 0.75;
            s.rough_b = m.roughness * 1.55;
            s.base = m.base * (1.0 + grain * 0.07);
        }
        Kind::BrushedRadial => {
            let grain = streaks(radius, 420.0, footprint) + streaks(radius, 150.0, footprint) * 0.6;
            s.rough_t = m.roughness * 0.7;
            s.rough_b = m.roughness * 1.6;
            s.base = m.base * (1.0 + grain * 0.07);
        }
        Kind::Tape => {
            let winding = streaks(radius, 620.0, footprint) * 0.5
                + streaks(radius, 190.0, footprint) * 0.5
                + streaks(radius, 60.0, footprint) * 0.4;
            s.rough_t = m.roughness * 0.8;
            s.rough_b = m.roughness * 1.7;
            s.base = m.base * (1.0 + winding * 0.30);
        }
    }
    let rim = (1.0 - n.dot(v).max(0.0)).powi(5) * (0.10 + 0.55 * scene.beat) * f.ao;
    let c = light_surface(&s, f.variance) + extra + scene.accent * rim;
    (tone_map(c), 1.0)
}

fn glass(f: &Fragment, m: &Material, n: Vec3, v: Vec3, scene: &Lighting) -> (Vec3, f32) {
    let grazing = 1.0 - n.dot(v).max(0.0);
    let strength = if f.front { 1.0 } else { 0.45 };
    let fresnel = (0.04 + 0.96 * grazing.powi(5)) * strength;
    let gloss = (m.roughness * m.roughness + f.variance.sqrt() * 0.7)
        .sqrt()
        .min(1.0);
    let r = reflect(v, n);
    let streak = if f.front { glare(r) * 1.3 } else { 0.0 };
    let reflected = (studio(r, gloss, 0.0) + Vec3::splat(streak)) * fresnel;
    let body = (m.alpha * (1.0 + 2.6 * grazing * grazing)).clamp(0.0, 0.9);
    let rim = grazing.powi(5) * (0.05 + 0.3 * scene.beat);
    let c = tone_map(m.base.tint(irradiance(n)) * body + reflected + scene.accent * rim);
    let opacity = (body + fresnel * 0.6).max(c.x).max(c.y).max(c.z);
    (c, opacity.clamp(0.0, 1.0))
}
