// Interactive 3D song art: studio-lit physically based shading, rendered into a
// multisampled premultiplied-linear target, then composited over the halo and
// ground shadow as the straight-alpha sRGB pixels GPUI blends.
//
// `shade.rs` mirrors this file for machines without a usable GPU. Keep them in
// step: constants and material kinds are shared by value, not by name.

const PI = 3.14159265;

const KIND_COVER = 1u;
const KIND_GROOVE = 2u;
const KIND_DISC = 3u;
const KIND_BRUSHED_LINEAR = 4u;
const KIND_BRUSHED_RADIAL = 5u;
const KIND_GLASS = 6u;
const KIND_TAPE = 7u;

struct Material {
    base: vec3f,
    kind: f32,
    roughness: f32,
    metallic: f32,
    coat: f32,
    alpha: f32,
}

struct Globals {
    clip_from_world: mat4x4f,
    world_from_object: mat4x4f,
    eye: vec4f,
    accent_linear: vec3f,
    beat: f32,
    accent_srgb: vec3f,
    spin: f32,
    // Ellipse centre y, radii, opacity.
    shadow: vec4f,
    // Radius, opacity, canvas size in pixels, supersampling factor.
    halo: vec4f,
    materials: array<Material, 32>,
}

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var cover_texture: texture_2d<f32>;
@group(0) @binding(2) var cover_sampler: sampler;

// ---- Geometry ---------------------------------------------------------------

struct VertexIn {
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
    @location(2) uv: vec2f,
    @location(3) pivot: vec2f,
    // Spin rate, ambient occlusion, material index.
    @location(4) extra: vec3f,
}

struct VertexOut {
    @builtin(position) clip: vec4f,
    @location(0) world: vec3f,
    // Centroid keeps normals of sub-pixel bevels from extrapolating.
    @location(1) @interpolate(perspective, centroid) normal: vec3f,
    @location(2) uv: vec2f,
    // Object-space offset from the pivot, after spinning.
    @location(3) local: vec3f,
    @location(4) ao: f32,
    @location(5) @interpolate(flat) material: u32,
}

@vertex
fn vs_mesh(in: VertexIn) -> VertexOut {
    let angle = -in.extra.x * globals.spin;
    let s = sin(angle);
    let c = cos(angle);
    let spin = mat2x2f(c, s, -s, c);
    let offset = spin * (in.position.xy - in.pivot);
    let object = vec4f(in.pivot + offset, in.position.z, 1.0);
    let normal = vec4f(spin * in.normal.xy, in.normal.z, 0.0);

    var out: VertexOut;
    let world = globals.world_from_object * object;
    out.clip = globals.clip_from_world * world;
    out.world = world.xyz;
    out.normal = (globals.world_from_object * normal).xyz;
    out.uv = in.uv;
    out.local = vec3f(offset, in.position.z);
    out.ao = in.extra.y;
    out.material = u32(in.extra.z + 0.5);
    return out;
}

// ---- Studio -----------------------------------------------------------------

struct Light {
    direction: vec3f,
    color: vec3f,
}

// Key softbox, side strip, top fill and back rim.
fn studio_light(i: u32) -> Light {
    switch i {
        case 0u: { return Light(vec3f(-0.4983, 0.5980, 0.6279), vec3f(1.00, 0.97, 0.93) * 2.6); }
        case 1u: { return Light(vec3f(0.8165, 0.1633, 0.5538), vec3f(0.90, 0.95, 1.00) * 1.1); }
        case 2u: { return Light(vec3f(0.1961, 0.9806, 0.0000), vec3f(1.0) * 0.9); }
        default: { return Light(vec3f(0.3522, 0.4528, -0.8191), vec3f(0.92, 0.96, 1.00) * 1.4); }
    }
}

// Soft-edged rectangular emitter at unit distance along `d`, seen towards `r`.
fn softbox(r: vec3f, d: vec3f, half_size: vec2f, tilt: f32, blur: f32) -> f32 {
    let facing = dot(r, d);
    if facing <= 0.02 {
        return 0.0;
    }
    let side = normalize(cross(vec3f(0.0, 1.0, 0.0), d));
    let up = cross(d, side);
    let raw = vec2f(dot(r, side), dot(r, up)) / facing;
    let p = vec2f(raw.x + raw.y * tilt, raw.y - raw.x * tilt);
    let soft = 0.05 + blur * 1.1;
    let inner = half_size - min(vec2f(soft), half_size);
    let edge = vec2f(1.0) - smoothstep(inner, half_size + soft, abs(p));
    let spread = half_size / (half_size + vec2f(blur * 0.8));
    return edge.x * edge.y * spread.x * spread.y;
}

// Radiance of the studio towards `r`, pre-blurred for `roughness`. The camera side
// is kept dark for dielectrics (`metallic` 0) so gloss never veils the artwork.
fn studio(r: vec3f, roughness: f32, metallic: f32) -> vec3f {
    let blur = roughness * roughness * 1.6 + roughness * 0.15;
    var c = mix(vec3f(0.035, 0.037, 0.042), vec3f(0.16, 0.165, 0.18), smoothstep(-0.75, 0.15, r.y));
    c = mix(c, vec3f(0.34, 0.35, 0.37), smoothstep(0.05, 1.0, r.y));
    c *= mix(1.0 - 0.75 * smoothstep(0.55, 0.95, r.z), 1.9, metallic);
    c += vec3f(1.00, 0.97, 0.93) * 2.3
        * softbox(r, studio_light(0u).direction, vec2f(0.36, 0.25), 0.35, blur);
    c += vec3f(0.90, 0.95, 1.00) * 2.0
        * softbox(r, studio_light(1u).direction, vec2f(0.10, 0.85), 0.10, blur);
    c += vec3f(0.92, 0.96, 1.00) * 1.8
        * softbox(r, studio_light(3u).direction, vec2f(0.55, 0.22), 0.0, blur);
    return c;
}

// Window streaks only clear coats and acrylic are sharp enough to show.
fn glare(r: vec3f) -> f32 {
    let x = dot(r, vec3f(0.8944, 0.4472, 0.0)) + 0.50;
    let wide = smoothstep(-0.006, 0.006, x) * (1.0 - smoothstep(0.0, 0.24, x));
    let y = x - 1.02;
    let thin = smoothstep(-0.006, 0.006, y) * (1.0 - smoothstep(0.0, 0.16, y));
    return (wide + thin * 0.8) * smoothstep(0.1, 0.5, r.z);
}

// Diffuse lighting, normalised so a surface facing the viewer keeps its colour.
fn irradiance(n: vec3f) -> vec3f {
    let sky = mix(vec3f(0.42, 0.42, 0.44), vec3f(0.68, 0.68, 0.69), n.y * 0.5 + 0.5);
    let key = max(dot(n, studio_light(0u).direction) * 0.85 + 0.15, 0.0);
    let side = max(dot(n, studio_light(1u).direction), 0.0);
    let rim = max(dot(n, studio_light(3u).direction), 0.0);
    return sky + vec3f(0.46, 0.45, 0.435) * key + vec3f(0.20, 0.205, 0.21) * side
        + vec3f(0.20, 0.21, 0.22) * rim;
}

// ---- Reflectance ------------------------------------------------------------

fn fresnel(f0: vec3f, cosine: f32) -> vec3f {
    let k = pow(1.0 - clamp(cosine, 0.0, 1.0), 5.0);
    return f0 + (vec3f(1.0) - f0) * k;
}

// Karis' analytic fit of the split-sum environment BRDF.
fn environment_brdf(f0: vec3f, roughness: f32, nov: f32) -> vec3f {
    let r = roughness * vec4f(-1.0, -0.0275, -0.572, 0.022) + vec4f(1.0, 0.0425, 1.04, -0.04);
    let a = min(r.x * r.x, exp2(-9.28 * nov)) * r.x + r.y;
    return f0 * (-1.04 * a + r.z) + vec3f(1.04 * a + r.w);
}

// Anisotropic GGX lobe (Burley) with a height-correlated-ish visibility term.
// `a_t` is the roughness along the tangent, `a_b` across it. `peak` compresses the
// lobe: a flat face can mirror a lamp all at once and must not burn out.
fn ggx(
    n: vec3f, t: vec3f, v: vec3f, l: vec3f, f0: vec3f, a_t: f32, a_b: f32, peak: f32,
) -> vec3f {
    let nol = dot(n, l);
    if nol <= 0.0 {
        return vec3f(0.0);
    }
    let nov = max(dot(n, v), 0.02);
    let h = normalize(l + v);
    let b = cross(n, t);
    let x = dot(t, h) / a_t;
    let y = dot(b, h) / a_b;
    let z = dot(n, h);
    let q = x * x + y * y + z * z;
    let d = 1.0 / (PI * a_t * a_b * q * q);
    let k = sqrt(a_t * a_b) * 0.5;
    let vis = 0.25 / ((nol * (1.0 - k) + k) * (nov * (1.0 - k) + k));
    let lobe = d * vis * nol;
    return fresnel(f0, dot(h, v)) * lobe / (1.0 + lobe / peak);
}

// ---- Procedural detail ------------------------------------------------------

fn hash(x: f32) -> f32 {
    let s = fract(x * 0.1031);
    let t = s * (s + 33.33);
    return fract(t * (t + t));
}

// Band-limited 1D noise in -1..1: vanishes once features shrink below a pixel.
fn streaks(x: f32, frequency: f32, footprint: f32) -> f32 {
    let p = x * frequency;
    let i = floor(p);
    let f = fract(p);
    let value = mix(hash(i), hash(i + 1.0), f * f * (3.0 - 2.0 * f)) * 2.0 - 1.0;
    return value * (1.0 - smoothstep(0.25, 0.8, footprint * frequency));
}

// Antialiased ring of half-width `w` at radius `at`.
fn ring(r: f32, at: f32, w: f32, footprint: f32) -> f32 {
    let aa = max(footprint, 1e-5);
    return clamp((w - abs(r - at)) / aa + 0.5, 0.0, 1.0) * min(1.0, 2.0 * w / aa);
}

fn track_gaps(r: f32, footprint: f32) -> f32 {
    return ring(r, 0.768, 0.0028, footprint) + ring(r, 0.689, 0.0028, footprint)
        + ring(r, 0.602, 0.0028, footprint) + ring(r, 0.531, 0.0028, footprint)
        + ring(r, 0.447, 0.0028, footprint);
}

fn bump(x: f32) -> f32 {
    return max(1.0 - x * x, 0.0);
}

// Approximate linear RGB of a wavelength in nanometres.
fn spectrum(nm: f32) -> vec3f {
    let x = (nm - 400.0) / 300.0;
    if x < 0.0 || x > 1.0 {
        return vec3f(0.0);
    }
    return vec3f(
        bump(3.55 * (x - 0.70)) + 0.35 * bump(6.0 * (x - 0.06)),
        bump(3.2 * (x - 0.48)),
        bump(3.6 * (x - 0.20)),
    );
}

// Light diffracted by the 1.6 µm track pitch of a compact disc.
fn diffraction(t: vec3f, radial: vec3f, v: vec3f, n: vec3f) -> vec3f {
    var sum = vec3f(0.0);
    for (var i = 0u; i < 4u; i++) {
        let light = studio_light(i);
        let across = dot(t, light.direction + v);
        let path = abs(dot(radial, light.direction) + dot(radial, v)) * 1600.0;
        let glow = exp(-across * across * 14.0) * smoothstep(0.0, 0.2, dot(n, light.direction));
        sum += (spectrum(path) + spectrum(path * 0.5) * 0.7 + spectrum(path / 3.0) * 0.4)
            * glow * light.color;
    }
    return sum;
}

// ---- Surface ----------------------------------------------------------------

// Identity for mid-tones, soft shoulder above, so artwork keeps its colours.
fn tone_map(c: vec3f) -> vec3f {
    let knee = 0.72;
    let over = max(c - vec3f(knee), vec3f(0.0));
    let rolled = vec3f(knee) + (1.0 - knee) * (vec3f(1.0) - exp(-over / (1.0 - knee)));
    return select(c, rolled, c > vec3f(knee));
}

struct Surface {
    n: vec3f,
    v: vec3f,
    t: vec3f,
    base: vec3f,
    metallic: f32,
    rough_t: f32,
    rough_b: f32,
    coat: f32,
    ao: f32,
    // Weight of the directional highlights.
    sheen: f32,
    // Where those highlights level off.
    peak: f32,
    // Weight of the blurred studio reflection.
    mirror: f32,
}

fn light_surface(s: Surface, variance: f32) -> vec3f {
    let nov = max(dot(s.n, s.v), 0.02);
    let r = reflect(-s.v, s.n);
    let f0 = mix(vec3f(0.04), s.base, s.metallic);
    let rough_t = min(sqrt(s.rough_t * s.rough_t * s.rough_t * s.rough_t + variance), 1.0);
    let rough_b = min(sqrt(s.rough_b * s.rough_b * s.rough_b * s.rough_b + variance), 1.0);
    let blended = sqrt(sqrt(rough_t * rough_b));
    let open = mix(1.0, s.ao, 0.8);

    var c = s.base * (1.0 - s.metallic) * irradiance(s.n) * s.ao;
    c += studio(r, blended, s.metallic) * environment_brdf(f0, blended, nov)
        * open * s.mirror;
    for (var i = 0u; i < 4u; i++) {
        let light = studio_light(i);
        // The softboxes already cover mirror-like reflections.
        let share = smoothstep(0.1, 0.45, blended) * s.sheen * open;
        c += ggx(s.n, s.t, s.v, light.direction, f0, max(rough_t, 0.02), max(rough_b, 0.02),
            s.peak) * light.color * share;
    }
    if s.coat > 0.0 {
        let f = (0.04 + 0.96 * pow(1.0 - nov, 5.0)) * s.coat;
        let gloss = min(sqrt(0.0001 + variance), 1.0);
        c = c * (1.0 - f) + (studio(r, sqrt(gloss), 0.0) + vec3f(glare(r) * 1.3)) * f * open;
    }
    return c;
}

fn tangent_on(n: vec3f, direction: vec3f) -> vec3f {
    let t = direction - n * dot(n, direction);
    let len = length(t);
    if len < 1e-4 {
        return normalize(cross(n, vec3f(0.5774, 0.5774, 0.5774)));
    }
    return t / len;
}

fn to_world(v: vec3f) -> vec3f {
    return (globals.world_from_object * vec4f(v, 0.0)).xyz;
}

@fragment
fn fs_mesh(in: VertexOut, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    // Everything that needs derivatives or implicit LOD runs before any branch.
    let cover = textureSample(cover_texture, cover_sampler, in.uv).rgb;
    let radius = length(in.local.xy);
    let radius_footprint = fwidth(radius);
    let line_footprint = fwidth(in.local.y);
    var n = normalize(in.normal);
    let dx = dpdx(n);
    let dy = dpdy(n);
    let variance = min(0.5 * (dot(dx, dx) + dot(dy, dy)), 0.12);

    let m = globals.materials[in.material];
    let kind = u32(m.kind + 0.5);
    let v = normalize(globals.eye.xyz - in.world);
    if !front {
        n = -n;
    }

    if kind == KIND_GLASS {
        return glass(m, n, v, front, variance);
    }

    var s: Surface;
    s.n = n;
    s.v = v;
    s.base = m.base;
    s.metallic = m.metallic;
    s.rough_t = m.roughness;
    s.rough_b = m.roughness;
    s.coat = m.coat;
    s.ao = in.ao;
    s.sheen = mix(0.5, 0.85, m.metallic);
    s.peak = mix(1.0, 0.30, m.metallic);
    s.mirror = mix(1.0, 0.8, m.metallic);

    let around = tangent_on(n, to_world(vec3f(-in.local.y, in.local.x, 0.0)));
    s.t = around;
    var extra = vec3f(0.0);
    switch kind {
        case KIND_COVER: {
            s.base = m.base * cover;
        }
        case KIND_GROOVE: {
            let gap = min(track_gaps(radius, radius_footprint), 1.0);
            let loud = streaks(radius, 38.0, radius_footprint) * 0.5
                + streaks(radius, 110.0, radius_footprint) * 0.35
                + streaks(radius, 270.0, radius_footprint) * 0.3;
            let pitch = 0.0078;
            let visible = 1.0 - smoothstep(0.22, 0.55, radius_footprint / pitch);
            let radial = cross(around, n);
            let wave = sin(radius / pitch * 2.0 * PI) * 0.16 * visible * (1.0 - gap);
            s.n = normalize(n + radial * wave);
            s.sheen = 1.1;
            s.peak = 0.85;
            s.mirror = 0.35;
            s.rough_t = 0.28;
            s.rough_b = mix(0.66 + loud * 0.10, 0.34, gap);
            s.base = m.base * (1.0 + loud * 0.35 + gap * 0.9);
        }
        case KIND_DISC: {
            let radial = cross(around, n);
            s.rough_t = 0.18;
            s.rough_b = 0.42;
            s.peak = 0.10;
            s.mirror = 0.65;
            extra = diffraction(around, radial, v, n) * 0.42 + m.base * 0.12;
        }
        case KIND_BRUSHED_LINEAR: {
            let grain = streaks(in.local.y, 420.0, line_footprint)
                + streaks(in.local.y + 7.3, 160.0, line_footprint) * 0.6;
            s.t = tangent_on(n, to_world(vec3f(1.0, 0.0, 0.0)));
            s.rough_t = m.roughness * 0.75;
            s.rough_b = m.roughness * 1.55;
            s.base = m.base * (1.0 + grain * 0.07);
        }
        case KIND_BRUSHED_RADIAL: {
            let grain = streaks(radius, 420.0, radius_footprint)
                + streaks(radius, 150.0, radius_footprint) * 0.6;
            s.rough_t = m.roughness * 0.7;
            s.rough_b = m.roughness * 1.6;
            s.base = m.base * (1.0 + grain * 0.07);
        }
        case KIND_TAPE: {
            let winding = streaks(radius, 620.0, radius_footprint) * 0.5
                + streaks(radius, 190.0, radius_footprint) * 0.5
                + streaks(radius, 60.0, radius_footprint) * 0.4;
            s.rough_t = m.roughness * 0.8;
            s.rough_b = m.roughness * 1.7;
            s.base = m.base * (1.0 + winding * 0.30);
        }
        default: {}
    }

    var c = light_surface(s, variance) + extra;
    // Accent light wrapping round the silhouette, swelling with the beat.
    let rim = pow(1.0 - max(dot(n, v), 0.0), 5.0);
    c += globals.accent_linear * rim * (0.10 + 0.55 * globals.beat) * in.ao;
    return vec4f(tone_map(c), 1.0);
}

fn glass(m: Material, n: vec3f, v: vec3f, front: bool, variance: f32) -> vec4f {
    let nov = max(dot(n, v), 0.0);
    let grazing = 1.0 - nov;
    let f = (0.04 + 0.96 * pow(grazing, 5.0)) * select(0.45, 1.0, front);
    let gloss = min(sqrt(m.roughness * m.roughness + sqrt(variance) * 0.7), 1.0);
    let r = reflect(-v, n);
    let streak = select(0.0, glare(r) * 1.3, front);
    let reflected = (studio(r, gloss, 0.0) + vec3f(streak)) * f;
    // Longer paths through the plastic near the silhouette tint it more.
    let body = clamp(m.alpha * (1.0 + 2.6 * grazing * grazing), 0.0, 0.9);
    let rim = pow(grazing, 5.0) * (0.05 + 0.3 * globals.beat);
    let c = m.base * irradiance(n) * body + reflected + globals.accent_linear * rim;
    let mapped = tone_map(c);
    let opacity = clamp(max(body + f * 0.6, max(mapped.r, max(mapped.g, mapped.b))), 0.0, 1.0);
    return vec4f(mapped, opacity);
}

// ---- Composite --------------------------------------------------------------

@group(0) @binding(3) var object_texture: texture_2d<f32>;

@vertex
fn vs_fullscreen(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

fn encode_srgb(c: vec3f) -> vec3f {
    let curve = 1.055 * pow(max(c, vec3f(0.0)), vec3f(1.0 / 2.4)) - vec3f(0.055);
    return select(curve, c * 12.92, c <= vec3f(0.0031308));
}

@fragment
fn fs_composite(@builtin(position) at: vec4f) -> @location(0) vec4f {
    // Average the supersampled block behind this pixel.
    let factor = u32(globals.halo.w + 0.5);
    let corner = vec2u(at.xy) * factor;
    var object = vec4f(0.0);
    for (var y = 0u; y < factor; y++) {
        for (var x = 0u; x < factor; x++) {
            object += textureLoad(object_texture, corner + vec2u(x, y), 0);
        }
    }
    object /= f32(factor * factor);
    let p = at.xy / globals.halo.z;

    let centre = p - vec2f(0.5, 0.49);
    let d = min(dot(centre, centre) / (globals.halo.x * globals.halo.x), 1.0);
    let glow = pow(1.0 - d, 2.6) * globals.halo.y;

    let q = (p - vec2f(0.5, globals.shadow.x)) / globals.shadow.yz;
    let e = min(dot(q, q), 1.0);
    let shade = pow(1.0 - e, 1.8) * globals.shadow.w;

    // GPUI blends sRGB-encoded values, so layers stack in that space too.
    let solid = clamp(object.a, 0.0, 1.0);
    let color = encode_srgb(clamp(object.rgb / max(solid, 1e-4), vec3f(0.0), vec3f(1.0)));
    let behind = glow * (1.0 - shade);
    let alpha = solid + (1.0 - solid) * (shade + behind);
    let premultiplied = color * solid + globals.accent_srgb * behind * (1.0 - solid);
    // Fully clear pixels keep the halo colour so filtering never pulls in black.
    let straight = select(globals.accent_srgb, premultiplied / max(alpha, 1e-4), alpha > 1e-4);

    let noise = fract(52.9829189 * fract(dot(floor(at.xy), vec2f(0.06711056, 0.00583715)))) - 0.5;
    let dither = noise / 255.0;
    let faded = select(0.0, alpha + dither * step(0.002, alpha) * step(alpha, 0.998), alpha > 0.0);
    return vec4f(straight + vec3f(dither) * step(0.002, solid), faded);
}
