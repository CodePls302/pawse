//! 3D wavetrain spectrometer visualizations: rolling history ring buffer of
//! recent spectrum frames projected into 3D perspective with depth attenuation,
//! horizon foreshortening, and theme-matched colours.
//!
//! Three distinct variants:
//! - [`SpectrumStyle::Wavetrain3D`]: 3D perspective ridgelines with back-to-front
//!   occlusion skirts, glowing crests, and subtle receding floor grid.
//! - [`SpectrumStyle::WavetrainRibbon3D`]: Flowing layered luminous ribbons with
//!   vertical translucent gradient curtains and bright leading wave crest.
//! - [`SpectrumStyle::WavetrainMesh3D`]: 3D perspective wireframe terrain mesh
//!   connecting both frequency ridges and longitudinal time rails over shaded facets.

use std::collections::VecDeque;

use gpui::{Hsla, Path, Pixels, Point, Window, linear_color_stop, linear_gradient, point, px};

use super::paint::{self, Frame, Palette, hue};
use crate::settings_store::SpectrumStyle;

/// Number of historical spectrum slices kept in the rolling wavetrain buffer.
pub const HISTORY_DEPTH: usize = 28;
/// Number of log-frequency sample points across each wavetrain slice.
pub const SLICE_BINS: usize = 52;
/// Fixed cadence for shifting a new slice into depth so scroll speed is
/// consistent across 30 / 60 / 120 fps frame rates.
const SLICE_INTERVAL_SECS: f32 = 1.0 / 26.0;
const SETTLED_EPS: f32 = 0.008;
const SOLID: (Point<f32>, Point<f32>, Point<f32>) = (point(0., 1.), point(0., 1.), point(0., 1.));

/// Rolling ring buffer of normalized (`0.0..=1.0`) spectrum frames for 3D
/// wavetrain rendering.
#[derive(Debug, Clone)]
pub struct WavetrainHistory {
    capacity: usize,
    bins: usize,
    /// `front()` is the newest (closest to viewer) slice; `back()` is the oldest.
    slices: VecDeque<Vec<f32>>,
    accum_dt: f32,
    scratch: Vec<f32>,
}

impl Default for WavetrainHistory {
    fn default() -> Self {
        Self::new(HISTORY_DEPTH, SLICE_BINS)
    }
}

impl WavetrainHistory {
    pub fn new(capacity: usize, bins: usize) -> Self {
        let capacity = capacity.max(2);
        let bins = bins.max(4);
        let mut slices = VecDeque::with_capacity(capacity);
        for _ in 0..capacity {
            slices.push_back(vec![0.0; bins]);
        }
        Self {
            capacity,
            bins,
            slices,
            accum_dt: 0.0,
            scratch: Vec::with_capacity(bins),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn bins(&self) -> usize {
        self.bins
    }

    pub fn reset(&mut self) {
        for slice in &mut self.slices {
            slice.fill(0.0);
        }
        self.accum_dt = 0.0;
    }

    pub fn is_settled(&self) -> bool {
        self.slices
            .iter()
            .all(|slice| slice.iter().all(|&v| v < SETTLED_EPS))
    }

    /// Push the latest spectrum snapshot into the ring buffer.
    ///
    /// The leading (front) slice always updates immediately for low-latency
    /// audio response; deeper slices advance smoothly at `SLICE_INTERVAL_SECS`.
    pub fn push_frame(&mut self, freqs: &[f32], levels: &[f32], range: (f32, f32), dt: f32) {
        paint::fold_bars_into(freqs, levels, range, self.bins, &mut self.scratch);
        paint::monstercat_filter(&mut self.scratch, 1.55);
        self.push_normalized(&self.scratch.clone(), dt);
    }

    /// Directly pushes a pre-normalized `0..=1` slice (also handy for tests).
    pub fn push_normalized(&mut self, values: &[f32], dt: f32) {
        let dt = dt.clamp(0.0, 0.25);
        self.accum_dt += dt;
        let shifts = ((self.accum_dt / SLICE_INTERVAL_SECS).floor() as usize).min(3);
        if shifts > 0 {
            self.accum_dt -= shifts as f32 * SLICE_INTERVAL_SECS;
            for _ in 0..shifts {
                if let Some(mut recycled) = self.slices.pop_back() {
                    if recycled.len() != self.bins {
                        recycled.resize(self.bins, 0.0);
                    }
                    // Blend slightly toward the previous front slice so multi-step
                    // catch-up stays visually continuous.
                    if let Some(prev_front) = self.slices.front() {
                        for (dst, (&src, &old)) in recycled
                            .iter_mut()
                            .zip(values.iter().zip(prev_front.iter()))
                        {
                            *dst = (src * 0.72 + old * 0.28).clamp(0.0, 1.0);
                        }
                    } else {
                        for (dst, &src) in recycled.iter_mut().zip(values.iter()) {
                            *dst = src.clamp(0.0, 1.0);
                        }
                    }
                    self.slices.push_front(recycled);
                }
            }
        }
        // Always track the live leading edge cleanly.
        if let Some(front) = self.slices.front_mut() {
            for (dst, &src) in front.iter_mut().zip(values.iter()) {
                *dst = (*dst * 0.25 + src.clamp(0.0, 1.0) * 0.75).clamp(0.0, 1.0);
            }
        }
    }

    /// Slices ordered back-to-front (oldest first, newest last) paired with
    /// normalized depth `depth_t` in `0.0` (front) ..= `1.0` (back).
    pub fn back_to_front(&self) -> impl Iterator<Item = (f32, &[f32])> {
        let denom = self.slices.len().saturating_sub(1).max(1) as f32;
        self.slices
            .iter()
            .enumerate()
            .rev()
            .map(move |(idx, slice)| (idx as f32 / denom, slice.as_slice()))
    }
}

/// Parameters controlling the 3D perspective camera projection.
#[derive(Debug, Clone, Copy)]
pub struct PerspectiveParams {
    pub width: f32,
    pub height: f32,
    /// Y coordinate of the distant horizon line (in plot-local px).
    pub horizon_y: f32,
    /// Y coordinate of the front-most baseline (in plot-local px).
    pub near_y: f32,
    /// Perspective depth compression factor (larger = stronger vanishing convergence).
    pub fov_scale: f32,
    /// Horizontal width fraction used by the front-most slice.
    pub near_width_frac: f32,
    /// Maximum vertical lift (px) of a full-scale `1.0` wave peak at the front slice.
    pub amplitude_px: f32,
    /// Optional gentle horizontal perspective banking/skew for ribbon flow.
    pub skew_x: f32,
}

impl PerspectiveParams {
    pub fn for_style(style: SpectrumStyle, width: f32, height: f32) -> Self {
        match style {
            SpectrumStyle::Wavetrain3D => Self {
                width,
                height,
                horizon_y: height * 0.16,
                near_y: height * 0.94,
                fov_scale: 1.45,
                near_width_frac: 0.96,
                amplitude_px: height * 0.44,
                skew_x: 0.0,
            },
            SpectrumStyle::WavetrainRibbon3D => Self {
                width,
                height,
                horizon_y: height * 0.14,
                near_y: height * 0.92,
                fov_scale: 1.25,
                near_width_frac: 0.94,
                amplitude_px: height * 0.42,
                skew_x: width * 0.045,
            },
            SpectrumStyle::WavetrainMesh3D => Self {
                width,
                height,
                horizon_y: height * 0.18,
                near_y: height * 0.95,
                fov_scale: 1.65,
                near_width_frac: 0.98,
                amplitude_px: height * 0.40,
                skew_x: 0.0,
            },
            _ => Self {
                width,
                height,
                horizon_y: height * 0.16,
                near_y: height * 0.94,
                fov_scale: 1.4,
                near_width_frac: 0.96,
                amplitude_px: height * 0.42,
                skew_x: 0.0,
            },
        }
    }
}

/// Projects a point at frequency fraction `u` (`0..=1`), normalized depth
/// `depth_t` (`0.0` = front/newest, `1.0` = back/oldest), and amplitude `amp`
/// (`0..=1`) into 2D plot coordinates.
pub fn project_point(u: f32, depth_t: f32, amp: f32, p: &PerspectiveParams) -> Point<f32> {
    let d = depth_t.clamp(0.0, 1.0);
    let persp = 1.0 / (1.0 + d * p.fov_scale);
    let center_x = p.width * 0.5 + p.skew_x * (d - 0.35);
    let span = p.width * p.near_width_frac * persp;
    let x = center_x + (u - 0.5) * span;
    let base_y = p.horizon_y + (p.near_y - p.horizon_y) * persp;
    // Slight edge taper at extremes so perspective silhouettes read cleanly.
    let y = (base_y - amp.clamp(0.0, 1.0) * p.amplitude_px * persp).max(1.5);
    point(x, y)
}

/// Depth opacity attenuation: near slices are vivid, distant slices fade into haze.
pub fn depth_alpha(depth_t: f32) -> f32 {
    let d = depth_t.clamp(0.0, 1.0);
    (1.0 - d * 0.82).powf(1.35).clamp(0.08, 1.0)
}

/// Stroke thickness attenuation with depth.
pub fn depth_stroke(depth_t: f32, front_px: f32, back_px: f32) -> f32 {
    let d = depth_t.clamp(0.0, 1.0);
    front_px + (back_px - front_px) * d
}

fn slice_color(palette: Palette, depth_t: f32, alpha: f32) -> Hsla {
    if palette.rainbow {
        hue(depth_t * 0.85, alpha)
    } else if depth_t > 0.45 && palette.signal != palette.accent {
        // Subtle dual-tone depth blend in Cyberpunk themes (accent near -> signal far).
        let mix = ((depth_t - 0.45) / 0.55).clamp(0.0, 1.0);
        let a = palette.accent;
        let b = palette.signal;
        gpui::hsla(
            a.h + (b.h - a.h) * mix,
            a.s + (b.s - a.s) * mix,
            a.l + (b.l - a.l) * mix,
            alpha,
        )
    } else {
        let mut c = palette.accent;
        // Slightly cool/darken distant slices in dark mode, soften in light mode.
        if palette.is_dark {
            c.l = (c.l * (1.0 - depth_t * 0.28)).clamp(0.18, 0.88);
        } else {
            c.l = (c.l + (1.0 - c.l) * depth_t * 0.25).clamp(0.15, 0.85);
        }
        c.opacity(alpha)
    }
}

fn occlusion_fill(palette: Palette, depth_t: f32) -> Hsla {
    if palette.is_dark {
        gpui::hsla(
            0.0,
            0.0,
            0.03,
            (0.76 * (1.0 - depth_t * 0.5)).clamp(0.18, 0.78),
        )
    } else {
        gpui::hsla(
            0.0,
            0.0,
            0.96,
            (0.68 * (1.0 - depth_t * 0.45)).clamp(0.16, 0.7),
        )
    }
}

/// Main entry point invoked by `spectrum_view::paint::draw`.
pub fn draw(
    frame: &Frame,
    history: &WavetrainHistory,
    origin: Point<Pixels>,
    width: f32,
    height: f32,
    window: &mut Window,
) {
    if width < 16. || height < 12. {
        return;
    }
    let params = PerspectiveParams::for_style(frame.style, width, height);
    match frame.style {
        SpectrumStyle::Wavetrain3D => draw_ridges(frame.palette, history, origin, &params, window),
        SpectrumStyle::WavetrainRibbon3D => {
            draw_ribbon(frame.palette, history, origin, &params, window)
        }
        SpectrumStyle::WavetrainMesh3D => {
            draw_mesh(frame.palette, history, origin, &params, window)
        }
        _ => draw_ridges(frame.palette, history, origin, &params, window),
    }
}

/// Variant 1: 3D Perspective Ridgelines with back-to-front occlusion skirts,
/// receding perspective floor grid, and luminous frequency crests.
fn draw_ridges(
    palette: Palette,
    history: &WavetrainHistory,
    origin: Point<Pixels>,
    params: &PerspectiveParams,
    window: &mut Window,
) {
    // Receding perspective guide rails on the floor plane for strong 3D cues.
    paint_floor_grid(palette, origin, params, 7, 0.11, window);

    let bins = history.bins();
    let inv_bins = 1.0 / bins.saturating_sub(1).max(1) as f32;
    let mut pts = Vec::with_capacity(bins);
    let mut base_pts = Vec::with_capacity(bins);

    for (depth_t, slice) in history.back_to_front() {
        pts.clear();
        base_pts.clear();
        for (i, &amp) in slice.iter().enumerate() {
            let u = i as f32 * inv_bins;
            pts.push(project_point(u, depth_t, amp, params));
            base_pts.push(project_point(u, depth_t, 0.0, params));
        }

        // 1. Back-to-front occlusion skirt so near ridges visibly block far ridges.
        let skirt = build_skirt_path(origin, &pts, &base_pts);
        let fade = depth_alpha(depth_t);
        let tint_top = slice_color(palette, depth_t, fade * 0.24);
        let occlude = occlusion_fill(palette, depth_t);
        window.paint_path(
            skirt,
            linear_gradient(
                180.,
                linear_color_stop(tint_top, 0.),
                linear_color_stop(occlude, 1.),
            ),
        );

        // 2. Luminous ridge crest stroke.
        let stroke_w = depth_stroke(depth_t, 2.2, 0.85);
        if let Some(crest) = build_polyline_path(origin, &pts, stroke_w) {
            if palette.rainbow {
                let a = fade * 0.95;
                window.paint_path(
                    crest,
                    linear_gradient(
                        90.,
                        linear_color_stop(hue(0.0, a), 0.),
                        linear_color_stop(hue(1.0, a), 1.),
                    ),
                );
            } else {
                window.paint_path(crest, slice_color(palette, depth_t, fade * 0.95));
            }
        }
    }
}

/// Variant 2: Flowing 3D Layered Ribbons with translucent glowing curtains and
/// a bright leading crest.
fn draw_ribbon(
    palette: Palette,
    history: &WavetrainHistory,
    origin: Point<Pixels>,
    params: &PerspectiveParams,
    window: &mut Window,
) {
    let bins = history.bins();
    let inv_bins = 1.0 / bins.saturating_sub(1).max(1) as f32;
    let mut pts = Vec::with_capacity(bins);
    let mut base_pts = Vec::with_capacity(bins);

    // Subtle horizon glow line
    let h_left = project_point(0.0, 1.0, 0.0, params);
    let h_right = project_point(1.0, 1.0, 0.0, params);
    if let Some(horizon) = build_polyline_path(origin, &[h_left, h_right], 1.0) {
        window.paint_path(horizon, palette.fg.opacity(0.12));
    }

    // Draw every other slice in deep background, every slice in foreground,
    // giving clean translucent ribbon separation.
    for (idx, (depth_t, slice)) in history.back_to_front().enumerate() {
        if depth_t > 0.38 && idx % 2 == 1 {
            continue;
        }
        pts.clear();
        base_pts.clear();
        for (i, &amp) in slice.iter().enumerate() {
            let u = i as f32 * inv_bins;
            pts.push(project_point(u, depth_t, amp, params));
            base_pts.push(project_point(u, depth_t, 0.0, params));
        }

        let fade = depth_alpha(depth_t);
        let curtain = build_skirt_path(origin, &pts, &base_pts);
        let top_alpha = fade * 0.36;
        let bot_alpha = fade * 0.02;

        if palette.rainbow {
            window.paint_path(
                curtain,
                linear_gradient(
                    90.,
                    linear_color_stop(hue(0.0, top_alpha * 0.72), 0.),
                    linear_color_stop(hue(1.0, top_alpha * 0.72), 1.),
                ),
            );
        } else {
            let c = slice_color(palette, depth_t, 1.0);
            window.paint_path(
                curtain,
                linear_gradient(
                    180.,
                    linear_color_stop(c.opacity(top_alpha), 0.),
                    linear_color_stop(c.opacity(bot_alpha), 1.),
                ),
            );
        }

        // Soft outer glow halo on the closest few ribbons
        if depth_t < 0.22 {
            let halo_w = depth_stroke(depth_t, 5.5, 2.5);
            if let Some(halo) = build_polyline_path(origin, &pts, halo_w) {
                window.paint_path(
                    halo,
                    slice_color(palette, depth_t, (1.0 - depth_t * 3.0).max(0.0) * 0.22),
                );
            }
        }

        let stroke_w = depth_stroke(depth_t, 2.5, 0.9);
        if let Some(crest) = build_polyline_path(origin, &pts, stroke_w) {
            if palette.rainbow {
                window.paint_path(
                    crest,
                    linear_gradient(
                        90.,
                        linear_color_stop(hue(0.0, fade * 0.95), 0.),
                        linear_color_stop(hue(1.0, fade * 0.95), 1.),
                    ),
                );
            } else {
                let mut crest_c = slice_color(palette, depth_t, fade * 0.96);
                if depth_t < 0.08 && palette.is_dark {
                    crest_c.l = (crest_c.l + 0.16).min(0.95);
                }
                window.paint_path(crest, crest_c);
            }
        }
    }
}

/// Variant 3: 3D Perspective Wireframe Terrain Mesh — draws shaded terrain
/// strips between consecutive depth slices plus both transverse (frequency)
/// and longitudinal (time-receding) mesh lines.
fn draw_mesh(
    palette: Palette,
    history: &WavetrainHistory,
    origin: Point<Pixels>,
    params: &PerspectiveParams,
    window: &mut Window,
) {
    // Subsample bins slightly so mesh cells read as crisp 3D quads.
    const MESH_COLS: usize = 24;
    const MESH_ROWS: usize = 16;

    let all: Vec<(f32, &[f32])> = history.back_to_front().collect();
    if all.len() < 2 {
        return;
    }

    // Pick evenly spaced depth rows from back (0) to front (all.len() - 1).
    let row_count = MESH_ROWS.min(all.len());
    let mut grid: Vec<(f32, Vec<Point<f32>>, f32)> = Vec::with_capacity(row_count);
    for r in 0..row_count {
        let src_ix = (r * (all.len() - 1)) / (row_count - 1).max(1);
        let (depth_t, slice) = all[src_ix];
        let mut row_pts = Vec::with_capacity(MESH_COLS);
        let mut row_peak = 0.0_f32;
        for c in 0..MESH_COLS {
            let u = c as f32 / (MESH_COLS - 1) as f32;
            let s_ix = ((u * (slice.len().saturating_sub(1)) as f32).round() as usize)
                .min(slice.len().saturating_sub(1));
            let amp = slice[s_ix];
            row_peak = row_peak.max(amp);
            row_pts.push(project_point(u, depth_t, amp, params));
        }
        grid.push((depth_t, row_pts, row_peak));
    }

    // Paint back-to-front quad bands + longitudinal connectors + ridge wireframe.
    let at = |p: Point<f32>| point(origin.x + px(p.x), origin.y + px(p.y));
    for r in 0..(grid.len() - 1) {
        let (depth_far, ref far_row, _) = grid[r];
        let (depth_near, ref near_row, near_peak) = grid[r + 1];
        let fade = depth_alpha(depth_near);

        // Translucent terrain surface band connecting far_row -> near_row
        let mut surface = Path::new(at(far_row[0]));
        surface.vertices.reserve((MESH_COLS - 1) * 6);
        for c in 0..(MESH_COLS - 1) {
            let a = at(far_row[c]);
            let b = at(far_row[c + 1]);
            let d = at(near_row[c]);
            let e = at(near_row[c + 1]);
            surface.push_triangle((a, b, e), SOLID);
            surface.push_triangle((a, e, d), SOLID);
        }
        let surface_alpha = fade * (0.08 + 0.16 * near_peak);
        let base_occlude = occlusion_fill(palette, depth_near).opacity(fade * 0.55);
        window.paint_path(surface, base_occlude);

        let mut surface_tint = Path::new(at(far_row[0]));
        surface_tint.vertices.reserve((MESH_COLS - 1) * 6);
        for c in 0..(MESH_COLS - 1) {
            let a = at(far_row[c]);
            let b = at(far_row[c + 1]);
            let d = at(near_row[c]);
            let e = at(near_row[c + 1]);
            surface_tint.push_triangle((a, b, e), SOLID);
            surface_tint.push_triangle((a, e, d), SOLID);
        }
        window.paint_path(
            surface_tint,
            slice_color(palette, (depth_far + depth_near) * 0.5, surface_alpha),
        );

        // Longitudinal (depth-axis) wireframe struts for this band
        let strut_w = depth_stroke(depth_near, 1.15, 0.55);
        let mut struts: Option<Path<Pixels>> = None;
        for c in 0..MESH_COLS {
            append_segment(&mut struts, origin, far_row[c], near_row[c], strut_w);
        }
        if let Some(path) = struts {
            window.paint_path(path, slice_color(palette, depth_near, fade * 0.55));
        }

        // Transverse (frequency-axis) ridge wireframe on the nearer row
        let ridge_w = depth_stroke(depth_near, 1.85, 0.75);
        if let Some(ridge) = build_polyline_path(origin, near_row, ridge_w) {
            if palette.rainbow {
                window.paint_path(
                    ridge,
                    linear_gradient(
                        90.,
                        linear_color_stop(hue(0.0, fade * 0.92), 0.),
                        linear_color_stop(hue(1.0, fade * 0.92), 1.),
                    ),
                );
            } else {
                window.paint_path(ridge, slice_color(palette, depth_near, fade * 0.92));
            }
        }
    }
}

fn paint_floor_grid(
    palette: Palette,
    origin: Point<Pixels>,
    params: &PerspectiveParams,
    vertical_lines: usize,
    alpha: f32,
    window: &mut Window,
) {
    let mut path: Option<Path<Pixels>> = None;
    let denom = vertical_lines.saturating_sub(1).max(1) as f32;
    for i in 0..vertical_lines {
        let u = i as f32 / denom;
        let near = project_point(u, 0.0, 0.0, params);
        let far = project_point(u, 1.0, 0.0, params);
        append_segment(&mut path, origin, near, far, 0.85);
    }
    for d in [0.0_f32, 0.35, 0.7, 1.0] {
        let left = project_point(0.0, d, 0.0, params);
        let right = project_point(1.0, d, 0.0, params);
        append_segment(&mut path, origin, left, right, 0.8);
    }
    if let Some(path) = path {
        window.paint_path(path, palette.fg.opacity(alpha));
    }
}

fn build_skirt_path(
    origin: Point<Pixels>,
    top: &[Point<f32>],
    bottom: &[Point<f32>],
) -> Path<Pixels> {
    let at = |p: Point<f32>| point(origin.x + px(p.x), origin.y + px(p.y));
    let mut path = Path::new(at(top[0]));
    path.vertices.reserve(top.len().saturating_sub(1) * 6);
    for i in 0..top.len().saturating_sub(1) {
        let t0 = at(top[i]);
        let t1 = at(top[i + 1]);
        let b0 = at(bottom[i]);
        let b1 = at(bottom[i + 1]);
        path.push_triangle((t0, t1, b1), SOLID);
        path.push_triangle((t0, b1, b0), SOLID);
    }
    path
}

fn build_polyline_path(
    origin: Point<Pixels>,
    pts: &[Point<f32>],
    width: f32,
) -> Option<Path<Pixels>> {
    if pts.len() < 2 {
        return None;
    }
    let mut path: Option<Path<Pixels>> = None;
    for pair in pts.windows(2) {
        append_segment(&mut path, origin, pair[0], pair[1], width);
    }
    path
}

fn append_segment(
    path: &mut Option<Path<Pixels>>,
    origin: Point<Pixels>,
    a: Point<f32>,
    b: Point<f32>,
    width: f32,
) {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let len = dx.hypot(dy);
    if len < 1e-3 {
        return;
    }
    let half = width * 0.5;
    let nx = -dy / len * half;
    let ny = dx / len * half;
    let at = |x: f32, y: f32| point(origin.x + px(x), origin.y + px(y));
    let p0 = at(a.x + nx, a.y + ny);
    let p1 = at(b.x + nx, b.y + ny);
    let p2 = at(b.x - nx, b.y - ny);
    let p3 = at(a.x - nx, a.y - ny);
    let path = path.get_or_insert_with(|| Path::new(p0));
    path.push_triangle((p0, p1, p2), SOLID);
    path.push_triangle((p0, p2, p3), SOLID);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_buffer_shifts_history_and_settles_to_zero() {
        let mut hist = WavetrainHistory::new(6, 8);
        assert!(hist.is_settled());

        let peak = vec![0.8; 8];
        hist.push_normalized(&peak, SLICE_INTERVAL_SECS);
        assert!(!hist.is_settled());

        // Advance several frames of silence until the wave scrolls all the way out.
        let silent = vec![0.0; 8];
        for _ in 0..16 {
            hist.push_normalized(&silent, SLICE_INTERVAL_SECS);
        }
        assert!(
            hist.is_settled(),
            "silence should scroll through and settle"
        );

        hist.push_normalized(&peak, SLICE_INTERVAL_SECS);
        assert!(!hist.is_settled());
        hist.reset();
        assert!(hist.is_settled());
    }

    #[test]
    fn perspective_projection_narrows_and_rises_with_depth() {
        let p = PerspectiveParams::for_style(SpectrumStyle::Wavetrain3D, 800., 300.);
        let near_left = project_point(0.0, 0.0, 0.0, &p);
        let near_right = project_point(1.0, 0.0, 0.0, &p);
        let far_left = project_point(0.0, 1.0, 0.0, &p);
        let far_right = project_point(1.0, 1.0, 0.0, &p);

        let near_span = near_right.x - near_left.x;
        let far_span = far_right.x - far_left.x;
        assert!(
            far_span < near_span * 0.6,
            "far span {far_span} should converge toward horizon vs near span {near_span}"
        );
        assert!(
            far_left.y < near_left.y,
            "far baseline y={} should sit higher than near baseline y={}",
            far_left.y,
            near_left.y
        );

        let flat = project_point(0.5, 0.0, 0.0, &p);
        let tall = project_point(0.5, 0.0, 1.0, &p);
        assert!(tall.y < flat.y, "positive amplitude lifts peak upward");
    }

    #[test]
    fn depth_attenuation_is_monotonically_decreasing() {
        let a0 = depth_alpha(0.0);
        let a_mid = depth_alpha(0.5);
        let a1 = depth_alpha(1.0);
        assert!(a0 > a_mid && a_mid > a1 && a1 > 0.0);

        let s0 = depth_stroke(0.0, 2.2, 0.8);
        let s1 = depth_stroke(1.0, 2.2, 0.8);
        assert!(s0 > s1);
    }

    #[test]
    fn back_to_front_yields_oldest_depth_first_and_newest_last() {
        let hist = WavetrainHistory::new(5, 8);
        let depths: Vec<f32> = hist.back_to_front().map(|(d, _)| d).collect();
        assert_eq!(depths.len(), 5);
        assert!((depths[0] - 1.0).abs() < 1e-6);
        assert!(depths.last().unwrap().abs() < 1e-6);
        for w in depths.windows(2) {
            assert!(w[0] > w[1], "depths must decrease back-to-front");
        }
    }
}
