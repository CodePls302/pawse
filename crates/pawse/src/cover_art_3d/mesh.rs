//! The five 3D song art models, built as closed solids with real bevels,
//! recesses and bores so they hold up from every angle.
//!
//! Units: the widest silhouette is roughly `±0.9`. `+z` faces the viewer.

use std::f32::consts::{PI, TAU};

use super::geometry::{
    Builder, Contour, Frame, Mesh, Plate, Pocket, UvRect, circle, rounded_poly, rounded_rect,
};
use super::math::{Vec3, vec3};
use super::scene::Mat;
use crate::settings_store::CoverArt3DStyle;

/// Segments of every large circular silhouette.
const DISC_SEGMENTS: usize = 160;
const CORNER: usize = 8;
/// Height of the liner behind the cassette reels.
const CHAMBER_FLOOR: f32 = 0.003;
const SCREWS: [(f32, f32); 4] = [
    (-0.875, -0.535),
    (0.875, -0.535),
    (-0.875, 0.550),
    (0.875, 0.550),
];

pub fn build(style: CoverArt3DStyle) -> Mesh {
    let mut b = Builder::default();
    match style {
        CoverArt3DStyle::CdJewelCase => cd_jewel_case(&mut b),
        CoverArt3DStyle::Vinyl => vinyl(&mut b),
        CoverArt3DStyle::FloppyDisk => floppy_disk(&mut b),
        CoverArt3DStyle::Cube => cube(&mut b),
        CoverArt3DStyle::Cassette => cassette(&mut b),
    }
    b.finish()
}

fn slab(x: [f32; 2], y: [f32; 2], z: [f32; 2], bevel: f32, mat: Mat) -> Plate {
    let outline = rounded_rect(x[0], y[0], x[1], y[1], bevel * 1.5, 4);
    Plate::new(outline, z[0], z[1], bevel, mat)
}

// ---- CD jewel case ----------------------------------------------------------

fn cd_jewel_case(b: &mut Builder) {
    // Shift left so case plus protruding disc stay centred.
    let frame = Frame {
        origin: vec3(-0.085, 0.0, 0.0),
        ..Frame::IDENTITY
    };
    b.within(frame, jewel_case);
}

fn jewel_case(b: &mut Builder) {
    const W: f32 = 0.885;
    const H: f32 = 0.80;
    const ART: f32 = 0.78;
    const ART_X0: f32 = -0.695;
    const ART_X1: f32 = ART_X0 + ART * 2.0;

    // Booklet behind the lid, full-bleed cover on the front.
    let mut booklet = slab(
        [ART_X0, ART_X1],
        [-ART, ART],
        [0.032, 0.044],
        0.003,
        Mat::Paper,
    );
    booklet.front = Mat::CoverGloss;
    booklet.uv = UvRect::cover(ART_X0, -ART, ART_X1, ART);
    b.plate(&booklet);

    // Charcoal tray with the disc well sunk into it.
    let disc = [0.42, 0.0];
    let mut tray = slab(
        [-0.70, 0.872],
        [-0.783, 0.783],
        [-0.048, -0.010],
        0.004,
        Mat::Tray,
    );
    tray.front_pockets.push(
        Pocket::new(
            circle(0.085, 0.0, 0.70, 96),
            0.014,
            0.004,
            Mat::Tray,
            Mat::Tray,
        )
        .floor_ao(0.6),
    );
    b.plate(&tray);

    compact_disc(b, disc, 0.66, 0.006);

    // Rear insert, readable from behind.
    b.within(Frame::IDENTITY.flipped(), |b: &mut Builder| {
        let x = [-ART_X1, -ART_X0];
        let mut insert = slab(x, [-ART, ART], [0.0495, 0.0555], 0.002, Mat::Paper);
        insert.front = Mat::CoverInsert;
        insert.uv = UvRect::cover(x[0], -ART, x[1], ART);
        b.plate(&insert);
    });

    // Moulded grip ribs inside the clear hinge, on both faces.
    b.ribs(
        [-0.852, -0.715],
        [-0.765, 0.765],
        [0.006, 0.030],
        38,
        Mat::Ribs,
    );
    b.within(Frame::IDENTITY.flipped(), |b| {
        b.ribs(
            [0.715, 0.852],
            [-0.765, 0.765],
            [0.006, 0.034],
            38,
            Mat::Ribs,
        );
    });
    // Folded spine of the insert, a slice of the artwork along the left edge.
    let spine = Frame::facing(vec3(-0.862, 0.0, 0.0), Vec3::Y, -Vec3::X);
    b.within(spine, |b| {
        let mut strip = slab([-0.044, 0.044], [-ART, ART], [0.0, 0.005], 0.002, Mat::Ribs);
        strip.front = Mat::CoverInsert;
        strip.uv = UvRect::cover(-0.044, -ART, 0.044, ART);
        b.plate(&strip);
    });

    // Clear polystyrene shell: lid, back, hinge wall and top/bottom rails.
    let g = Mat::Acrylic;
    let lid = Plate::new(
        rounded_rect(-W, -H, W, H, 0.018, CORNER),
        0.050,
        0.066,
        0.006,
        g,
    );
    b.plate(&lid);
    let back = Plate::new(
        rounded_rect(-W, -H, W, H, 0.018, CORNER),
        -0.066,
        -0.0575,
        0.004,
        g,
    );
    b.plate(&back);
    b.plate(&slab(
        [-W + 0.002, -W + 0.016],
        [-H + 0.004, H - 0.004],
        [-0.057, 0.0495],
        0.003,
        g,
    ));
    for y in [-H + 0.002, H - 0.014] {
        b.plate(&slab(
            [-W + 0.018, W - 0.004],
            [y, y + 0.012],
            [-0.057, 0.0495],
            0.003,
            g,
        ));
    }
    // Hinge pivots at the two spine corners.
    for y in [-H + 0.03, H - 0.03] {
        let pivot = Frame::facing(vec3(-0.783, y, 0.0), Vec3::Z, Vec3::Y);
        b.within(pivot, |b| {
            b.plate(&Plate::new(
                circle(0.0, 0.0, 0.024, 32),
                -0.012,
                0.012,
                0.004,
                g,
            ));
        });
    }
}

fn compact_disc(b: &mut Builder, centre: [f32; 2], radius: f32, z: f32) {
    let h = 0.008;
    let (silver, rim, clear) = (Mat::CdMirror, Mat::CdRim, Mat::CdHub);
    let front = [
        (radius, 0.0, rim),
        (radius - 0.0015, h * 0.6, rim),
        (radius - 0.005, h * 0.92, rim),
        (radius - 0.010, h, rim),
        (radius - 0.018, h, silver),
        // Clear clamping area with its stacking ring and bore.
        (0.255, h, clear),
        (0.200, h, clear),
        (0.192, h + 0.004, clear),
        (0.180, h + 0.004, clear),
        (0.172, h, clear),
        (0.090, h, clear),
        (0.085, h * 0.85, clear),
        (0.0825, h * 0.5, clear),
    ];
    b.within(
        Frame {
            origin: vec3(0.0, 0.0, z),
            ..Frame::IDENTITY
        },
        |b| {
            b.spinning(centre, 0.0, |b| {
                b.lathe(centre, &both_sides(&front), radius, DISC_SEGMENTS)
            })
        },
    );
}

/// Mirror a rim-to-bore half profile into a closed cross-section.
fn both_sides(front: &[(f32, f32, Mat)]) -> Vec<(f32, f32, Mat)> {
    let mut profile = front.to_vec();
    for i in (0..front.len()).rev() {
        let (r, z, _) = front[i];
        if z.abs() < 1e-6 {
            continue;
        }
        // Segments run the other way round on the back, so each takes the
        // material of the point it arrives at.
        let mat = front[i.saturating_sub(1)].2;
        profile.push((r, -z, mat));
    }
    profile
}

// ---- Vinyl ------------------------------------------------------------------

fn vinyl(b: &mut Builder) {
    const R: f32 = 0.90;
    const LABEL: f32 = 0.302;
    let (lip, play, label) = (0.0185, 0.0140, 0.0180);
    let (smooth, groove) = (Mat::VinylSmooth, Mat::VinylGroove);
    let mut front = Vec::new();
    // Rounded outer edge, then the raised lead-in lip.
    for k in 0..=8 {
        let (s, c) = (PI * 0.5 * k as f32 / 8.0).sin_cos();
        front.push((R - 0.016 + 0.016 * c, lip * s, smooth));
    }
    front.extend([
        (0.874, lip, smooth),
        (0.869, lip * 0.97, smooth),
        (0.858, play * 1.03, smooth),
        (0.853, play, smooth),
        (0.838, play, groove),
        (0.372, play, smooth),
        // Collar up to the paper label, with the pressing ring around the bore.
        (0.3185, play, smooth),
        (0.314, play + 0.0006, smooth),
        (0.306, label - 0.0006, smooth),
        (LABEL, label, Mat::CoverLabel),
        (0.148, label, Mat::CoverLabel),
        (0.144, label - 0.0016, Mat::CoverLabel),
        (0.137, label - 0.0016, Mat::CoverLabel),
        (0.133, label, Mat::CoverLabel),
        (0.0300, label, Mat::CoverLabel),
        (0.0262, label - 0.0010, smooth),
        (0.0240, label - 0.0032, smooth),
        (0.0232, label - 0.0065, smooth),
    ]);
    b.spinning([0.0, 0.0], 1.0, |b| {
        b.lathe([0.0, 0.0], &both_sides(&front), LABEL, DISC_SEGMENTS);
    });
}

// ---- 3.5" floppy ------------------------------------------------------------

fn floppy_disk(b: &mut Builder) {
    const W: f32 = 0.80;
    const H: f32 = 0.83;
    const D: f32 = 0.040;
    let shell = Mat::FloppyShell;
    let recess = Mat::FloppyRecess;

    // Five-sided outline: the top-right corner is genuinely cut away.
    let outline = rounded_poly(
        &[
            (-W, -H, 0.035),
            (W, -H, 0.035),
            (W, H - 0.115, 0.022),
            (W - 0.115, H, 0.022),
            (-W, H, 0.035),
        ],
        CORNER,
    );
    let mut body = Plate::new(outline, -D, D, 0.013, shell);
    body.seam = 0.0035;

    let label = [-0.547, -0.780, 0.547, 0.314];
    // Shutter track, opened further where the sheet's window exposes the media.
    let track = |x0: f32, x1: f32, slot: f32| {
        let mut track = Pocket::new(
            rounded_rect(x0, 0.375, x1, 0.805, 0.016, CORNER),
            0.010,
            0.004,
            recess,
            recess,
        );
        track.inner.push(Pocket::new(
            rounded_rect(slot - 0.105, 0.450, slot + 0.105, 0.784, 0.014, CORNER),
            0.020,
            0.002,
            recess,
            recess,
        ));
        track
    };
    body.front_pockets = vec![
        // Adhesive label well.
        Pocket::new(
            rounded_rect(label[0], label[1], label[2], label[3], 0.030, CORNER),
            0.009,
            0.004,
            recess,
            recess,
        ),
        track(-0.375, 0.560, 0.145),
        // Write-protect window with its slider set back.
        Pocket::new(
            rounded_rect(-0.735, -0.765, -0.655, -0.670, 0.008, CORNER),
            0.045,
            0.004,
            recess,
            Mat::FloppySlider,
        )
        .floor_ao(0.55),
    ];
    // High-density sensing hole, straight through.
    body.holes = vec![rounded_rect(0.655, -0.765, 0.735, -0.670, 0.014, CORNER)];
    body.back_pockets = vec![
        track(-0.560, 0.375, -0.145),
        Pocket::new(circle(0.0, -0.10, 0.262, 96), 0.018, 0.006, recess, recess).floor_ao(0.5),
    ];
    b.plate(&body);

    // Sticker: paper carrier with the artwork printed inside a crisp border.
    let (x0, y0, x1, y1) = (
        label[0] + 0.008,
        label[1] + 0.008,
        label[2] - 0.008,
        label[3] - 0.008,
    );
    b.plate(&Plate::new(
        rounded_rect(x0, y0, x1, y1, 0.024, CORNER),
        D - 0.010,
        D - 0.0035,
        0.0015,
        Mat::Paper,
    ));
    let inset = 0.018;
    let (x0, y0, x1, y1) = (x0 + inset, y0 + inset, x1 - inset, y1 - inset);
    let mut art = Plate::new(
        rounded_rect(x0, y0, x1, y1, 0.012, CORNER),
        D - 0.0045,
        D - 0.0020,
        0.0008,
        Mat::CoverSatin,
    );
    art.uv = UvRect::cover(x0, y0, x1, y1);
    b.plate(&art);

    // Embossed insertion arrow.
    let arrow = rounded_poly(
        &[
            (-0.725, 0.590, 0.012),
            (-0.575, 0.590, 0.012),
            (-0.650, 0.725, 0.012),
        ],
        4,
    );
    b.plate(&Plate::new(arrow, D - 0.004, D + 0.008, 0.006, shell));

    sliding_shutter(b, D);
    drive_hub(b, D);
}

fn sliding_shutter(b: &mut Builder, d: f32) {
    let steel = Mat::Steel;
    let (x0, x1, y0, y1) = (-0.345, 0.290, 0.392, 0.842);
    // One folded sheet: the solid wraps the front, the top edge and the back.
    let mut shutter = Plate::new(
        rounded_rect(x0, y0, x1, y1, 0.014, CORNER),
        -d - 0.007,
        d + 0.007,
        0.006,
        steel,
    );
    let slot = |x0: f32, x1: f32| {
        Pocket::new(
            rounded_rect(x0, 0.462, x1, 0.772, 0.014, CORNER),
            0.034,
            0.004,
            steel,
            Mat::MagneticDisc,
        )
        .floor_ao(0.75)
    };
    // Shallow stiffening rib pressed into the sheet.
    let rib = |x0: f32, x1: f32| {
        Pocket::new(
            rounded_rect(x0, 0.450, x1, 0.784, 0.010, CORNER),
            0.004,
            0.0035,
            steel,
            steel,
        )
        .floor_ao(0.92)
    };
    shutter.front_pockets = vec![slot(0.055, 0.235), rib(-0.285, -0.262)];
    shutter.back_pockets = vec![slot(-0.235, -0.055), rib(0.262, 0.285)];
    b.plate(&shutter);
}

fn drive_hub(b: &mut Builder, d: f32) {
    let centre = [0.0, -0.10];
    let back = Frame::IDENTITY.flipped();
    b.within(back, |b| {
        b.spinning(centre, 0.0, |b| {
            let mut hub = Plate::new(
                circle(centre[0], centre[1], 0.225, 128),
                d - 0.019,
                d - 0.003,
                0.005,
                Mat::Hub,
            );
            let (cx, cy) = (centre[0], centre[1]);
            hub.front_pockets = vec![
                // Square spindle opening and the offset drive-pin slot.
                Pocket::new(
                    rounded_rect(cx - 0.040, cy - 0.040, cx + 0.040, cy + 0.040, 0.008, 6),
                    0.014,
                    0.003,
                    Mat::Hub,
                    Mat::Void,
                )
                .floor_ao(0.5),
                Pocket::new(
                    rounded_rect(cx + 0.085, cy - 0.030, cx + 0.150, cy + 0.065, 0.012, 6),
                    0.014,
                    0.003,
                    Mat::Hub,
                    Mat::Void,
                )
                .floor_ao(0.5),
            ];
            b.plate(&hub);
            // Raised centring collar around the spindle.
            let mut collar = Plate::new(circle(cx, cy, 0.078, 64), d - 0.005, d, 0.002, Mat::Hub);
            collar.holes = vec![rounded_rect(
                cx - 0.044,
                cy - 0.044,
                cx + 0.044,
                cy + 0.044,
                0.010,
                6,
            )];
            b.plate(&collar);
        });
    });
}

// ---- Cube -------------------------------------------------------------------

fn cube(b: &mut Builder) {
    const HALF: f32 = 0.60;
    const RADIUS: f32 = 0.055;
    const ART: f32 = 0.532;
    let mut pocket = Pocket::new(
        rounded_rect(-ART, -ART, ART, ART, 0.020, CORNER),
        0.010,
        0.005,
        Mat::CubeFrame,
        Mat::CoverClearcoat,
    )
    .floor_ao(1.0);
    pocket.uv = UvRect::cover(-ART, -ART, ART, ART);
    b.rounded_cube(HALF, RADIUS, Mat::CubeFrame, &pocket);
}

// ---- Cassette ---------------------------------------------------------------

fn cassette(b: &mut Builder) {
    const W: f32 = 0.94;
    const H: f32 = 0.60;
    const D: f32 = 0.085;
    const BRIDGE: f32 = 0.112;
    let shell = Mat::CassetteShell;

    // Main shell, notched below for the head bridge and on top for the
    // write-protect tabs.
    let outline = rounded_poly(
        &[
            (-W, -H, 0.045),
            (-0.64, -H, 0.010),
            (-0.64, -H + 0.05, 0.010),
            (0.64, -H + 0.05, 0.010),
            (0.64, -H, 0.010),
            (W, -H, 0.045),
            (W, H, 0.045),
            (0.80, H, 0.008),
            (0.80, H - 0.028, 0.008),
            (0.715, H - 0.028, 0.008),
            (0.715, H, 0.008),
            (-0.715, H, 0.008),
            (-0.715, H - 0.028, 0.008),
            (-0.80, H - 0.028, 0.008),
            (-0.80, H, 0.008),
            (-W, H, 0.045),
        ],
        CORNER,
    );
    let mut body = Plate::new(outline, -D, D, 0.0075, shell);
    body.seam = 0.005;
    // Label well, with the window chamber sunk through its floor almost to the
    // centre plane. Both faces get the same treatment.
    let mut well = Pocket::new(
        rounded_rect(-0.845, -0.300, 0.845, 0.520, 0.035, CORNER),
        0.006,
        0.003,
        shell,
        shell,
    );
    let window = |m: f32| {
        let (x0, y0, x1, y1) = (-0.610 - m, -0.150 - m, 0.610 + m, 0.180 + m);
        rounded_rect(x0, y0, x1, y1, 0.050 + m, CORNER)
    };
    well.inner.push(
        Pocket::new(
            window(0.0),
            D - 0.006 - CHAMBER_FLOOR,
            0.003,
            shell,
            Mat::Liner,
        )
        .floor_ao(0.8),
    );
    let mut face = vec![well];
    for (x, y) in SCREWS {
        face.push(Pocket::new(circle(x, y, 0.034, 40), 0.016, 0.004, shell, shell).floor_ao(0.45));
    }
    body.front_pockets = face.clone();
    body.back_pockets = face;
    b.plate(&body);

    for frame in [Frame::IDENTITY, Frame::IDENTITY.flipped()] {
        b.within(frame, |b| {
            j_label(b, &window, D);
            for (x, y) in SCREWS {
                screw(b, x, y, D - 0.018);
            }
            tape_chamber(b, frame.z.z);
            let pane = Plate::new(
                window(-0.003),
                D - 0.020,
                D - 0.0085,
                0.002,
                Mat::WindowGlass,
            );
            b.plate(&pane);
        });
    }

    head_bridge(b, H, BRIDGE);
}

/// Printed card label with a die-cut window.
fn j_label(b: &mut Builder, window: &impl Fn(f32) -> Contour, d: f32) {
    let mut card = Plate::new(
        rounded_rect(-0.838, -0.293, 0.838, 0.513, 0.028, CORNER),
        d - 0.0065,
        d - 0.0030,
        0.0010,
        Mat::Paper,
    );
    card.holes = vec![window(0.004)];
    b.plate(&card);
    let (x0, y0, x1, y1) = (-0.822, -0.277, 0.822, 0.497);
    let mut art = Plate::new(
        rounded_rect(x0, y0, x1, y1, 0.016, CORNER),
        d - 0.0040,
        d - 0.0012,
        0.0008,
        Mat::CoverSatin,
    );
    art.holes = vec![window(0.018)];
    art.uv = UvRect::cover(x0, y0, x1, y1);
    b.plate(&art);
}

fn screw(b: &mut Builder, x: f32, y: f32, z: f32) {
    let (a, w) = (0.0150, 0.0042);
    let r = 0.0012;
    let cross: Vec<_> = [
        (-w, -a),
        (w, -a),
        (w, -w),
        (a, -w),
        (a, w),
        (w, w),
        (w, a),
        (-w, a),
        (-w, w),
        (-a, w),
        (-a, -w),
        (-w, -w),
    ]
    .map(|(px, py)| (x + px, y + py, r))
    .to_vec();
    b.spinning([x, y], 0.0, |b| {
        let mut head = Plate::new(circle(x, y, 0.0285, 40), z, z + 0.011, 0.005, Mat::Screw);
        head.front_pockets = vec![
            Pocket::new(
                rounded_poly(&cross, 3),
                0.007,
                0.0008,
                Mat::Screw,
                Mat::Void,
            )
            .floor_ao(0.6),
        ];
        b.plate(&head);
    });
}

/// Reels, wound tape and rollers visible behind one window. `facing` is `-1.0`
/// on the back, so both sides show the same physical pair of packs.
fn tape_chamber(b: &mut Builder, facing: f32) {
    // Sunk a hair into the liner rather than resting on it.
    let floor = CHAMBER_FLOOR - 0.001;

    // Full reel on one side, take-up reel on the other, seen from either face.
    for (x, pack) in [(-0.385 * facing, 0.190), (0.385 * facing, 0.138)] {
        let centre = [x, 0.015];
        b.spinning(centre, 1.0, |b| {
            let (tape, flat) = (Mat::TapePack, 0.040);
            let pack_profile = [
                (pack, floor, tape),
                (pack, flat - 0.003, tape),
                (pack - 0.003, flat, tape),
                (0.070, flat, tape),
                (0.070, floor, tape),
            ];
            b.lathe(centre, &pack_profile, pack, 96);
            b.plate(&reel(centre, floor, 0.052));
        });
    }

    // Guide rollers with the strand of tape running between them.
    for x in [-0.565, 0.565] {
        let centre = [x, -0.108];
        b.spinning(centre, 3.0, |b| {
            let mut roller = Plate::new(
                circle(centre[0], centre[1], 0.030, 48),
                floor,
                0.050,
                0.004,
                Mat::Reel,
            );
            roller.front_pockets = vec![
                Pocket::new(
                    circle(centre[0], centre[1], 0.011, 24),
                    0.012,
                    0.002,
                    Mat::Reel,
                    Mat::Screw,
                )
                .floor_ao(0.7),
            ];
            b.plate(&roller);
        });
    }
    b.plate(&slab(
        [-0.565, 0.565],
        [-0.1405, -0.1365],
        [floor, 0.044],
        0.001,
        Mat::MagneticDisc,
    ));

    // Printed scale between the reels.
    for k in -2i32..=2 {
        let x = k as f32 * 0.042;
        let half = if k == 0 { 0.062 } else { 0.040 };
        b.plate(&slab(
            [x - 0.0032, x + 0.0032],
            [0.015 - half, 0.015 + half],
            [floor, floor + 0.0025],
            0.0006,
            Mat::Paper,
        ));
    }
}

/// White toothed hub with six drive splines pointing inwards.
fn reel(centre: [f32; 2], z0: f32, z1: f32) -> Plate {
    let (root, tip) = (0.0500, 0.0335);
    let mut corners = Vec::new();
    for k in 0..6 {
        let a = TAU * k as f32 / 6.0;
        // Parallel-sided tooth, then the open arc to the next one.
        for (da, r, round) in [(-0.13, root, 0.002), (-0.12, tip, 0.003)] {
            corners.push((a + da, r, round));
        }
        for (da, r, round) in [(0.12, tip, 0.003), (0.13, root, 0.002)] {
            corners.push((a + da, r, round));
        }
        for da in [0.28, 0.43, TAU / 12.0, 0.617, 0.767] {
            corners.push((a + da, root, 0.004));
        }
    }
    let spline: Vec<_> = corners
        .iter()
        .map(|&(a, r, round)| (centre[0] + a.cos() * r, centre[1] + a.sin() * r, round))
        .collect();
    let mut hub = Plate::new(
        circle(centre[0], centre[1], 0.078, 72),
        z0,
        z1,
        0.0018,
        Mat::Reel,
    );
    hub.holes = vec![rounded_poly(&spline, 3)];
    hub
}

/// Thicker trapezoid carrying the magnetic-head and capstan openings.
fn head_bridge(b: &mut Builder, h: f32, d: f32) {
    let mat = Mat::CassetteBridge;
    let (y0, y1) = (-h + 0.052, -h + 0.262);
    let sloped = rounded_poly(
        &[
            (-0.668, y0, 0.014),
            (0.668, y0, 0.014),
            (0.585, y1, 0.030),
            (-0.585, y1, 0.030),
        ],
        CORNER,
    );
    let mut bridge = Plate::new(sloped, -d, d, 0.012, mat);
    let mut holes = Vec::new();
    for (x, r) in [(-0.335, 0.034), (0.335, 0.034)] {
        holes.push(
            Pocket::new(circle(x, -h + 0.135, r, 48), 0.060, 0.005, mat, Mat::Void).floor_ao(0.4),
        );
    }
    for x in [-0.150, 0.150] {
        holes.push(
            Pocket::new(
                rounded_rect(x - 0.024, -h + 0.108, x + 0.024, -h + 0.156, 0.008, 6),
                0.060,
                0.004,
                mat,
                Mat::Void,
            )
            .floor_ao(0.4),
        );
    }
    bridge.front_pockets = holes.clone();
    bridge.back_pockets = holes;
    b.plate(&bridge);

    // Underside, facing down: openings for the head and the two capstans.
    let sole = Frame::facing(vec3(0.0, -h, 0.0), Vec3::Z, -Vec3::Y);
    b.within(sole, |b| {
        let mut plate = Plate::new(
            rounded_rect(-0.672, -d + 0.001, 0.672, d - 0.001, 0.016, CORNER),
            -0.054,
            0.010,
            0.007,
            mat,
        );
        let opening = |x0: f32, x1: f32, half: f32| {
            Pocket::new(
                rounded_rect(x0, -half, x1, half, 0.014, CORNER),
                0.052,
                0.004,
                mat,
                Mat::Void,
            )
            .floor_ao(0.5)
        };
        plate.front_pockets = vec![
            opening(-0.150, 0.150, 0.072),
            opening(-0.440, -0.235, 0.072),
            opening(0.235, 0.440, 0.072),
            opening(-0.600, -0.500, 0.052),
            opening(0.500, 0.600, 0.052),
        ];
        b.plate(&plate);
        // Tape crossing every opening, and the sprung felt pad behind the head.
        b.plate(&slab(
            [-0.610, 0.610],
            [-0.034, 0.034],
            [-0.030, -0.026],
            0.001,
            Mat::MagneticDisc,
        ));
        b.plate(&slab(
            [-0.105, 0.105],
            [-0.050, 0.050],
            [-0.041, -0.036],
            0.0015,
            Mat::Steel,
        ));
        b.plate(&slab(
            [-0.036, 0.036],
            [-0.030, 0.030],
            [-0.037, -0.0315],
            0.002,
            Mat::Paper,
        ));
    });
}

#[cfg(test)]
mod tests {
    use super::super::geometry::Vertex;
    use super::*;
    use std::collections::HashMap;

    fn triangles(mesh: &Mesh) -> impl Iterator<Item = [Vertex; 3]> + '_ {
        let indices = mesh.opaque.as_chunks::<3>().0.iter();
        indices
            .chain(mesh.glass.as_chunks::<3>().0)
            .map(|t| t.map(|i| mesh.vertices[i as usize]))
    }

    #[test]
    fn every_model_is_finite_dense_and_fits_its_framing() {
        for style in CoverArt3DStyle::ALL {
            let mesh = build(style);
            assert!(mesh.opaque.len() > 3 * 3_000, "{style:?} is too coarse");
            assert!(mesh.hull.len() > 20);
            for v in &mesh.vertices {
                assert!(
                    v.pos.length().is_finite() && v.pos.length() < 1.3,
                    "{style:?}"
                );
                assert!((v.normal.length() - 1.0).abs() < 1e-3, "{style:?}");
            }
        }
    }

    /// Winding drives culling, so a flipped triangle would be a visible hole.
    #[test]
    fn winding_agrees_with_the_smooth_normals() {
        for style in CoverArt3DStyle::ALL {
            let mesh = build(style);
            for [a, b, c] in triangles(&mesh) {
                let face = (b.pos - a.pos).cross(c.pos - a.pos);
                if face.length() < 1e-9 {
                    continue;
                }
                let n = a.normal + b.normal + c.normal;
                assert!(
                    face.normalize().dot(n) > 0.0,
                    "{style:?} {:?} faces inwards near {:?}",
                    a.mat,
                    a.pos
                );
            }
        }
    }

    /// Every edge is shared by exactly one opposite edge: no gaps at any angle.
    #[test]
    fn every_solid_is_watertight() {
        for style in CoverArt3DStyle::ALL {
            let mesh = build(style);
            let key = |v: Vec3| [v.x, v.y, v.z].map(|c| (f64::from(c) * 2e5).round() as i64);
            let mut edges: HashMap<_, i32> = HashMap::new();
            for t in triangles(&mesh) {
                let k = t.map(|v| key(v.pos));
                for (a, b) in [(k[0], k[1]), (k[1], k[2]), (k[2], k[0])] {
                    if a != b {
                        *edges.entry((a, b)).or_default() += 1;
                        *edges.entry((b, a)).or_default() -= 1;
                    }
                }
            }
            let open = edges.values().filter(|&&n| n != 0).count();
            assert_eq!(open, 0, "{style:?} has {open} unmatched edges");
        }
    }
}
