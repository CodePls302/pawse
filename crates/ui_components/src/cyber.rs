//! Shared Cyberpunk 2077 theme marker, adaptive HUD palette, and GPU-native
//! tactical geometry primitives (chamfered plates, signal rails, hazard seals,
//! and Kiroshi optical targeting brackets).
//!
//! Lives in `ui_components` so reusable widgets (`Slider`, `Settings`) and
//! `pawse` views share the exact same theme detection without reverse crate
//! dependencies. When `CyberpunkTheme::Off` is active, callers fall through to
//! their untouched stock rendering paths.

use gpui::{
    App, Bounds, Global, Hsla, Path, PathBuilder, Pixels, Point, Window, fill, point, px, rgb, size,
};
use gpui_component::ActiveTheme;

pub const NIGHT_CITY_NAME: &str = "Cyberpunk 2077 — Night City";
pub const TRAUMA_TEAM_NAME: &str = "Cyberpunk 2077 — Trauma Team";

const SOLID: (Point<f32>, Point<f32>, Point<f32>) = (point(0., 1.), point(0., 1.), point(0., 1.));

/// Active Cyberpunk 2077 theme variant.
///
/// Stored as a GPUI global and updated from `settings_store::apply_named_theme`
/// and `apply_theme` so live hover previews in the theme picker, startup
/// application, and `cover_skin` dynamic recoloring all stay synchronized.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CyberpunkTheme {
    #[default]
    Off,
    NightCity,
    TraumaTeam,
}

impl Global for CyberpunkTheme {}

impl CyberpunkTheme {
    pub fn from_theme_name(name: &str) -> Self {
        if name == NIGHT_CITY_NAME {
            Self::NightCity
        } else if name == TRAUMA_TEAM_NAME {
            Self::TraumaTeam
        } else {
            Self::Off
        }
    }

    pub fn is_active(self) -> bool {
        self != Self::Off
    }

    pub fn badge_label(self) -> &'static str {
        match self {
            Self::Off => "",
            Self::NightCity => "NC // 2077",
            Self::TraumaTeam => "TT // AV-4",
        }
    }

    pub fn optics_label(self) -> &'static str {
        match self {
            Self::Off => "",
            Self::NightCity => "KIROSHI // MK.IV",
            Self::TraumaTeam => "TRAUMA // AV-4",
        }
    }
}

pub fn active(cx: &App) -> CyberpunkTheme {
    cx.try_global::<CyberpunkTheme>()
        .copied()
        .unwrap_or_default()
}

pub fn is_active(cx: &App) -> bool {
    active(cx).is_active()
}

pub fn set_active(theme: CyberpunkTheme, cx: &mut App) {
    cx.set_global(theme);
}

/// Resolved HUD colors for the active Cyberpunk 2077 theme.
///
/// Primary/surface colors read live `cx.theme()` so dynamic cover-art recoloring
/// (`cover_skin`) flows through naturally, while signature signal, hazard-yellow,
/// and glow choices follow live `cx.theme().mode.is_dark()` so contrast stays
/// crisp even when a bright album cover flips a dark theme into light mode.
#[derive(Clone, Copy)]
pub struct CyberChrome {
    pub variant: CyberpunkTheme,
    pub is_dark: bool,
    pub primary: Hsla,
    pub primary_hover: Hsla,
    pub primary_fg: Hsla,
    pub signal: Hsla,
    pub yellow: Hsla,
    pub yellow_ink: Hsla,
    pub active_title: Hsla,
    pub rail: Hsla,
    pub border: Hsla,
    pub surface: Hsla,
    pub popover: Hsla,
    pub fg: Hsla,
    pub muted_fg: Hsla,
    pub badge_label: &'static str,
    pub optics_label: &'static str,
}

pub fn chrome(cx: &App) -> Option<CyberChrome> {
    let variant = active(cx);
    if !variant.is_active() {
        return None;
    }
    let theme = cx.theme();
    let is_dark = theme.mode.is_dark();
    let (signal, yellow, yellow_ink, active_title) = if is_dark {
        (
            rgb(0x00e8f2).into(),
            rgb(0xfcee0a).into(),
            rgb(0x14060a).into(),
            rgb(0xfcee0a).into(),
        )
    } else {
        (
            rgb(0xc41835).into(),
            rgb(0xf3e218).into(),
            rgb(0x0d2024).into(),
            theme.primary,
        )
    };
    Some(CyberChrome {
        variant,
        is_dark,
        primary: theme.primary,
        primary_hover: theme.primary_hover,
        primary_fg: theme.primary_foreground,
        signal,
        yellow,
        yellow_ink,
        active_title,
        rail: theme.border.opacity(if is_dark { 0.78 } else { 0.85 }),
        border: theme.border,
        surface: theme.group_box,
        popover: theme.popover,
        fg: theme.foreground,
        muted_fg: theme.muted_foreground,
        badge_label: variant.badge_label(),
        optics_label: variant.optics_label(),
    })
}

/// Parameters for a chamfered rectangular plate with optional top-right and
/// bottom-left 45-degree corner cuts.
#[derive(Clone, Copy)]
pub struct ChamferStyle {
    pub cut_tr: f32,
    pub cut_bl: f32,
    pub fill: Hsla,
    pub border: Option<(f32, Hsla)>,
}

fn push_quad(path: &mut Option<Path<Pixels>>, corners: [Point<Pixels>; 4]) {
    let [a, b, c, d] = corners;
    let path = path.get_or_insert_with(|| Path::new(a));
    path.push_triangle((a, b, c), SOLID);
    path.push_triangle((a, c, d), SOLID);
}

fn push_polygon(corners: &[Point<Pixels>]) -> Option<Path<Pixels>> {
    if corners.len() < 3 {
        return None;
    }
    let anchor = corners[0];
    let mut path = Path::new(anchor);
    for pair in corners[1..].windows(2) {
        path.push_triangle((anchor, pair[0], pair[1]), SOLID);
    }
    Some(path)
}

fn chamfer_vertices(bounds: Bounds<Pixels>, cut_tr: f32, cut_bl: f32) -> [Point<Pixels>; 6] {
    let w = f32::from(bounds.size.width).max(0.);
    let h = f32::from(bounds.size.height).max(0.);
    let max_cut = (w.min(h) * 0.45).max(0.);
    let tr = cut_tr.clamp(0., max_cut);
    let bl = cut_bl.clamp(0., max_cut);
    let x0 = bounds.origin.x;
    let y0 = bounds.origin.y;
    let x1 = x0 + bounds.size.width;
    let y1 = y0 + bounds.size.height;
    [
        point(x0, y0),
        point(x1 - px(tr), y0),
        point(x1, y0 + px(tr)),
        point(x1, y1),
        point(x0 + px(bl), y1),
        point(x0, y1 - px(bl)),
    ]
}

/// Paint a true convex chamfered plate (and optional 1px/2px perimeter stroke).
/// Because the fill is triangulated directly rather than masked by corner
/// triangles, it composites cleanly over blurred cover backdrops.
pub fn paint_chamfer(bounds: Bounds<Pixels>, style: ChamferStyle, window: &mut Window) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    if w < 1. || h < 1. {
        return;
    }
    let verts = chamfer_vertices(bounds, style.cut_tr, style.cut_bl);
    if style.fill.a > 0.
        && let Some(path) = push_polygon(&verts)
    {
        window.paint_path(path, style.fill);
    }
    if let Some((stroke_w, stroke_color)) = style.border
        && stroke_w > 0.
        && stroke_color.a > 0.
    {
        let inset = stroke_w * 0.5;
        let inner = Bounds::new(
            point(bounds.origin.x + px(inset), bounds.origin.y + px(inset)),
            size(px((w - stroke_w).max(0.)), px((h - stroke_w).max(0.))),
        );
        let sv = chamfer_vertices(inner, style.cut_tr, style.cut_bl);
        let mut builder = PathBuilder::stroke(px(stroke_w));
        builder.move_to(sv[0]);
        for &pt in &sv[1..] {
            builder.line_to(pt);
        }
        builder.close();
        if let Ok(path) = builder.build() {
            window.paint_path(path, stroke_color);
        }
    }
}

/// Paint a soft chamfered optical glow behind a cut-corner plate using
/// expanded low-alpha chamfer polygons so no square halo leaks past the cuts.
pub fn paint_chamfer_glow(
    bounds: Bounds<Pixels>,
    cut_tr: f32,
    cut_bl: f32,
    color: Hsla,
    window: &mut Window,
) {
    if color.a <= 0. {
        return;
    }
    for (spread, alpha) in [(6.0_f32, 0.06_f32), (3.5, 0.11), (1.5, 0.16)] {
        let expanded = Bounds::new(
            point(bounds.origin.x - px(spread), bounds.origin.y - px(spread)),
            size(
                bounds.size.width + px(spread * 2.),
                bounds.size.height + px(spread * 2.),
            ),
        );
        paint_chamfer(
            expanded,
            ChamferStyle {
                cut_tr: cut_tr + spread * 0.5,
                cut_bl: cut_bl + spread * 0.5,
                fill: color.opacity(alpha),
                border: None,
            },
            window,
        );
    }
}

/// Paint a crisp diagonal neon sliver tucked neatly inside the top-right
/// chamfer triangle so it never protrudes outside `bounds`.
pub fn paint_chamfer_sliver(
    bounds: Bounds<Pixels>,
    cut_tr: f32,
    gap: f32,
    thickness: f32,
    color: Hsla,
    window: &mut Window,
) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    if w < 6. || h < 6. || cut_tr < 3. || thickness <= 0. || color.a <= 0. {
        return;
    }
    let tr = cut_tr.min(w.min(h) * 0.45);
    // Keep the sliver bounded within the corner triangle [0, tr] x [0, tr].
    let d_in = (tr - gap * std::f32::consts::SQRT_2).max(0.);
    let d_out = (d_in - thickness * std::f32::consts::SQRT_2).max(0.);
    if d_in <= d_out + 0.25 {
        return;
    }
    let x1 = bounds.origin.x + bounds.size.width;
    let y0 = bounds.origin.y;
    let mut path = None;
    push_quad(
        &mut path,
        [
            point(x1 - px(d_in), y0),
            point(x1 - px(d_out), y0),
            point(x1, y0 + px(d_out)),
            point(x1, y0 + px(d_in)),
        ],
    );
    if let Some(path) = path {
        window.paint_path(path, color);
    }
}

/// Paint a precision horizontal HUD signal rail along the bottom of `bounds`:
/// 48px primary bar -> gap -> 3 diagonal registration slashes -> hairline -> right signal tick.
pub fn paint_signal_rail(
    bounds: Bounds<Pixels>,
    primary: Hsla,
    signal: Hsla,
    line: Hsla,
    window: &mut Window,
) {
    let w = f32::from(bounds.size.width);
    if w < 24. {
        return;
    }
    let x0 = bounds.origin.x;
    let y_bottom = bounds.origin.y + bounds.size.height;
    let bar_w = 48.0_f32.min(w * 0.25);

    // Base hairline across the full width
    window.paint_quad(fill(
        Bounds::new(
            point(x0, y_bottom - px(1.)),
            size(bounds.size.width, px(1.)),
        ),
        line,
    ));

    // Left primary anchor bar (2px tall)
    window.paint_quad(fill(
        Bounds::new(point(x0, y_bottom - px(2.)), size(px(bar_w), px(2.))),
        primary,
    ));

    // Three diagonal registration slashes after a small gap
    let mut slashes = None;
    let slash_start = bar_w + 8.;
    for i in 0..3 {
        let sx = slash_start + i as f32 * 6.;
        if sx + 5. >= w - 18. {
            break;
        }
        let y_top = y_bottom - px(3.);
        push_quad(
            &mut slashes,
            [
                point(x0 + px(sx + 2.), y_top),
                point(x0 + px(sx + 4.), y_top),
                point(x0 + px(sx + 2.), y_bottom),
                point(x0 + px(sx), y_bottom),
            ],
        );
    }
    if let Some(path) = slashes {
        window.paint_path(path, signal.opacity(0.85));
    }

    // Right-hand signal registration tick
    let right_tick = 14.0_f32.min(w * 0.1);
    window.paint_quad(fill(
        Bounds::new(
            point(x0 + bounds.size.width - px(right_tick), y_bottom - px(2.)),
            size(px(right_tick), px(2.)),
        ),
        signal,
    ));
}

/// Paint a top-anchored HUD signal rail flush against `bounds.origin.y`
/// (used by the Mini-Player top edge so the rail hugs the window frame).
pub fn paint_top_signal_rail(
    bounds: Bounds<Pixels>,
    primary: Hsla,
    signal: Hsla,
    line: Hsla,
    window: &mut Window,
) {
    let w = f32::from(bounds.size.width);
    if w < 24. {
        return;
    }
    let x0 = bounds.origin.x;
    let y0 = bounds.origin.y;
    let bar_w = 42.0_f32.min(w * 0.25);

    window.paint_quad(fill(
        Bounds::new(point(x0, y0), size(bounds.size.width, px(1.))),
        line,
    ));
    window.paint_quad(fill(
        Bounds::new(point(x0, y0), size(px(bar_w), px(2.))),
        primary,
    ));

    let mut slashes = None;
    let slash_start = bar_w + 7.;
    for i in 0..3 {
        let sx = slash_start + i as f32 * 6.;
        if sx + 5. >= w - 16. {
            break;
        }
        push_quad(
            &mut slashes,
            [
                point(x0 + px(sx + 2.), y0),
                point(x0 + px(sx + 4.), y0),
                point(x0 + px(sx + 2.), y0 + px(3.)),
                point(x0 + px(sx), y0 + px(3.)),
            ],
        );
    }
    if let Some(path) = slashes {
        window.paint_path(path, signal.opacity(0.85));
    }

    let right_tick = 12.0_f32.min(w * 0.1);
    window.paint_quad(fill(
        Bounds::new(
            point(x0 + bounds.size.width - px(right_tick), y0),
            size(px(right_tick), px(2.)),
        ),
        signal,
    ));
}

/// Paint a 1px perimeter border flush inside `bounds` without shrinking child
/// layout space.
pub fn paint_inset_border(bounds: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    if w < 2. || h < 2. || color.a <= 0. {
        return;
    }
    let x0 = bounds.origin.x;
    let y0 = bounds.origin.y;
    let x1 = x0 + bounds.size.width;
    let y1 = y0 + bounds.size.height;
    window.paint_quad(fill(
        Bounds::new(point(x0, y0), size(bounds.size.width, px(1.))),
        color,
    ));
    window.paint_quad(fill(
        Bounds::new(point(x0, y1 - px(1.)), size(bounds.size.width, px(1.))),
        color,
    ));
    window.paint_quad(fill(
        Bounds::new(point(x0, y0), size(px(1.), bounds.size.height)),
        color,
    ));
    window.paint_quad(fill(
        Bounds::new(point(x1 - px(1.), y0), size(px(1.), bounds.size.height)),
        color,
    ));
}

/// Paint a diagonal hazard-stripe equipment seal (yellow + dark ink stripes).
pub fn paint_hazard_seal(
    bounds: Bounds<Pixels>,
    stripe_w: f32,
    yellow: Hsla,
    ink: Hsla,
    window: &mut Window,
) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    if w < 2. || h < 2. || stripe_w <= 0. {
        return;
    }
    window.paint_quad(fill(bounds, yellow));
    let x0 = bounds.origin.x;
    let y0 = bounds.origin.y;
    let pitch = stripe_w * 2.;
    let mut stripes = None;
    let mut sx = -h;
    while sx < w + h {
        // Clip each diagonal band against [0, w] horizontally at top (y=0) and bottom (y=h)
        let top_l = (sx + h).clamp(0., w);
        let top_r = (sx + h + stripe_w).clamp(0., w);
        let bot_l = sx.clamp(0., w);
        let bot_r = (sx + stripe_w).clamp(0., w);
        if top_r > top_l && bot_r > bot_l {
            push_quad(
                &mut stripes,
                [
                    point(x0 + px(top_l), y0),
                    point(x0 + px(top_r), y0),
                    point(x0 + px(bot_r), y0 + px(h)),
                    point(x0 + px(bot_l), y0 + px(h)),
                ],
            );
        }
        sx += pitch;
    }
    if let Some(path) = stripes {
        window.paint_path(path, ink);
    }
}

/// Parameters for the footer's interrupted top rail + far-left hazard seal.
#[derive(Clone, Copy)]
pub struct FooterRailStyle {
    pub center_gap: f32,
    pub primary: Hsla,
    pub signal: Hsla,
    pub line: Hsla,
    pub yellow: Hsla,
    pub yellow_ink: Hsla,
}

/// Paint the footer's top HUD rail: interrupted at the center transport with
/// mirrored calibration ticks and a compact yellow/black equipment seal at left.
pub fn paint_footer_rail(bounds: Bounds<Pixels>, style: FooterRailStyle, window: &mut Window) {
    let w = f32::from(bounds.size.width);
    if w < 64. {
        return;
    }
    let x0 = bounds.origin.x;
    let y0 = bounds.origin.y;
    let center = w * 0.5;
    let half_gap = (style.center_gap * 0.5).min(w * 0.22);
    let left_end = (center - half_gap).max(0.);
    let right_start = (center + half_gap).min(w);

    if left_end > 0. {
        window.paint_quad(fill(
            Bounds::new(point(x0, y0), size(px(left_end), px(1.))),
            style.line,
        ));
        // Mirrored center-left calibration tick
        let tick_w = 14.0_f32.min(left_end);
        window.paint_quad(fill(
            Bounds::new(
                point(x0 + px(left_end - tick_w), y0),
                size(px(tick_w), px(2.)),
            ),
            style.primary,
        ));
    }
    if right_start < w {
        let right_len = w - right_start;
        window.paint_quad(fill(
            Bounds::new(point(x0 + px(right_start), y0), size(px(right_len), px(1.))),
            style.line,
        ));
        // Mirrored center-right calibration tick
        let tick_w = 14.0_f32.min(right_len);
        window.paint_quad(fill(
            Bounds::new(point(x0 + px(right_start), y0), size(px(tick_w), px(2.))),
            style.signal,
        ));
    }

    // Far-left equipment hazard seal (28x4px)
    let seal_w = 28.0_f32.min(left_end * 0.5);
    if seal_w >= 8. {
        paint_hazard_seal(
            Bounds::new(point(x0 + px(12.), y0), size(px(seal_w), px(4.))),
            3.5,
            style.yellow,
            style.yellow_ink,
            window,
        );
    }
}

/// Parameters for Kiroshi optical targeting corner brackets.
#[derive(Clone, Copy)]
pub struct BracketStyle {
    pub arm: f32,
    pub thickness: f32,
    pub primary: Hsla,
    pub signal: Hsla,
    pub yellow: Hsla,
    pub with_ticks: bool,
}

/// Paint four separated L-shaped optical brackets framing `bounds`.
/// Top-left & bottom-right take `primary`; top-right & bottom-left take `signal`.
pub fn paint_corner_brackets(bounds: Bounds<Pixels>, style: BracketStyle, window: &mut Window) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    if w < 12. || h < 12. {
        return;
    }
    let arm = style.arm.min(w * 0.35).min(h * 0.35);
    let t = style.thickness.max(1.);
    let x0 = bounds.origin.x;
    let y0 = bounds.origin.y;
    let x1 = x0 + bounds.size.width;
    let y1 = y0 + bounds.size.height;

    // Top-left (primary)
    window.paint_quad(fill(
        Bounds::new(point(x0, y0), size(px(arm), px(t))),
        style.primary,
    ));
    window.paint_quad(fill(
        Bounds::new(point(x0, y0), size(px(t), px(arm))),
        style.primary,
    ));

    // Top-right (signal)
    window.paint_quad(fill(
        Bounds::new(point(x1 - px(arm), y0), size(px(arm), px(t))),
        style.signal,
    ));
    window.paint_quad(fill(
        Bounds::new(point(x1 - px(t), y0), size(px(t), px(arm))),
        style.signal,
    ));

    // Bottom-left (signal)
    window.paint_quad(fill(
        Bounds::new(point(x0, y1 - px(t)), size(px(arm), px(t))),
        style.signal,
    ));
    window.paint_quad(fill(
        Bounds::new(point(x0, y1 - px(arm)), size(px(t), px(arm))),
        style.signal,
    ));

    // Bottom-right (primary)
    window.paint_quad(fill(
        Bounds::new(point(x1 - px(arm), y1 - px(t)), size(px(arm), px(t))),
        style.primary,
    ));
    window.paint_quad(fill(
        Bounds::new(point(x1 - px(t), y1 - px(arm)), size(px(t), px(arm))),
        style.primary,
    ));

    if style.with_ticks {
        // Three compact yellow equipment ticks tucked beside the bottom-right bracket
        for i in 0..3 {
            let tx = x1 - px(arm + 7. + i as f32 * 5.);
            window.paint_quad(fill(
                Bounds::new(point(tx, y1 - px(t + 1.)), size(px(3.), px(t + 1.))),
                style.yellow,
            ));
        }
        // Sparse vertical calibration marks along the right edge midpoint
        let mid_y = y0 + px(h * 0.5);
        for offset in [-14., -7., 0., 7., 14.] {
            let len = if offset == 0. { 6. } else { 3. };
            window.paint_quad(fill(
                Bounds::new(
                    point(x1 - px(len), mid_y + px(offset)),
                    size(px(len), px(1.)),
                ),
                style.signal.opacity(0.65),
            ));
        }
    }
}

/// Paint minimal corner ticks (e.g. for thumbnails, quick menu, and mini-player).
pub fn paint_mini_brackets(
    bounds: Bounds<Pixels>,
    arm: f32,
    thickness: f32,
    primary: Hsla,
    signal: Hsla,
    window: &mut Window,
) {
    paint_corner_brackets(
        bounds,
        BracketStyle {
            arm,
            thickness,
            primary,
            signal,
            yellow: primary,
            with_ticks: false,
        },
        window,
    );
}
