//! What moves with the music: the spectrum in its styles, the wave beside the playing
//! playlist and the glow behind the app. Drawn only when a view asks, so an app that is not
//! on screen computes nothing.

use app_core::playlist_look::EffectiveSpectrumSettings;
use app_core::settings::{CoverArt3DStyle, SpectrumColor, SpectrumGain, SpectrumStyle};
use i18n::SharedString;
use look::backdrop::{self, Glow};
use look::canvas::{Bounds, point, size};
use look::color::Hsla;
use look::playlist_waveform;
use look::spectrum_layout::{legend, points_for, release_seconds};
use look::spectrum_paint::{self as paint, Frame, Palette};
use look::themes::Theme;
use look::wavetrain::WavetrainHistory;
use spectrum::{Analyzer, Settings, ZONES};

use crate::art::{Art, Surroundings, Touch};
use crate::mesh::Mesh;
use crate::player::Player;

/// Enough for soft bars and the little wave.
const FEW_POINTS: usize = 64;
const TEXT_REFRESH: f32 = 0.125;
const SWEEP_SECONDS: f32 = 2.6;

pub struct Visual {
    analyzer: Analyzer,
    wavetrain: WavetrainHistory,
    style: SpectrumStyle,
    color: SpectrumColor,
    gain: SpectrumGain,
    palette: Palette,
    cover_luma: f32,
    rate: u32,
    legend: SharedString,
    zone_text: [SharedString; ZONES.len()],
    readout: Option<(usize, SharedString)>,
    /// Seconds: since the texts changed, and since the first frame.
    text_age: f32,
    clock: f32,
    still: bool,
    backdrop: (f32, f32),
    bars: Vec<f32>,
    glows: Vec<Glow>,
    /// Built when the first 3D cover shows.
    art: Option<Art>,
    primary: Hsla,
    pub mesh: Mesh,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Picture {
    Spectrum,
    LiveWave,
    RestingWave,
}

pub fn palette(color: SpectrumColor, theme: &Theme) -> Palette {
    let accent = match color {
        SpectrumColor::Rainbow => paint::hue(0.15, 1.),
        other => other.rgb().map_or(theme.primary, look::color::rgb),
    };
    let own = |special: Hsla| if theme.cyberpunk { special } else { accent };
    Palette {
        accent,
        fg: theme.foreground,
        muted: theme.muted_foreground,
        signal: own(theme.signal),
        yellow: own(theme.yellow),
        yellow_ink: theme.yellow_ink,
        is_dark: theme.dark,
        rainbow: color == SpectrumColor::Rainbow,
        themed: color == SpectrumColor::Theme,
    }
}

/// Braindance belongs to the Cyberpunk themes; elsewhere it shows as Monstercat.
pub fn shown_style(style: SpectrumStyle, theme: &Theme) -> SpectrumStyle {
    if style == SpectrumStyle::Braindance && !theme.cyberpunk {
        SpectrumStyle::Monstercat
    } else {
        style
    }
}

impl Default for Visual {
    fn default() -> Self {
        let theme = look::themes::theme(None, true);
        Self {
            analyzer: Analyzer::new(),
            wavetrain: WavetrainHistory::default(),
            style: SpectrumStyle::default(),
            color: SpectrumColor::default(),
            gain: SpectrumGain::default(),
            palette: palette(SpectrumColor::default(), &theme),
            cover_luma: 1.,
            rate: 0,
            legend: SharedString::default(),
            zone_text: Default::default(),
            readout: None,
            text_age: f32::MAX,
            clock: 0.,
            still: false,
            backdrop: (0., 0.),
            bars: Vec::new(),
            glows: Vec::new(),
            art: None,
            primary: theme.primary,
            mesh: Mesh::default(),
        }
    }
}

impl Visual {
    /// `still` is Android's wish for no animations.
    pub fn configure(
        &mut self,
        settings: &EffectiveSpectrumSettings,
        theme: &Theme,
        cover_luma: f32,
        still: bool,
    ) {
        self.style = shown_style(settings.style, theme);
        self.color = settings.color;
        self.gain = settings.gain;
        self.palette = palette(settings.color, theme);
        self.primary = theme.primary;
        self.cover_luma = cover_luma;
        self.still = still;
        self.backdrop = (settings.backdrop_blur, settings.backdrop_opacity / 100.);
        let settings = Settings {
            smoothing_octaves: settings.smoothing.octaves(self.style),
            tilt_db_per_octave: settings.tilt.db_per_octave(),
            release_seconds: release_seconds(self.style),
        };
        self.analyzer.set_settings(settings);
        self.legend = legend(settings, self.rate).into();
    }

    /// Bring the curve up to what is audible at `head`; `None` for a paused player. `width`
    /// is that of the big spectrum, or 0 when only the small ones show. `false` once
    /// everything has settled.
    pub fn advance(
        &mut self,
        player: &Player,
        head: Option<u64>,
        seconds: f32,
        width: f32,
    ) -> bool {
        let points = points_for(self.style, width).filter(|_| width > 0.);
        self.analyzer.set_points(points.unwrap_or(FEW_POINTS));
        self.clock = (self.clock + seconds) % (SWEEP_SECONDS * 1_000.);
        self.text_age += seconds;
        let rate = player.hear(head, &mut self.analyzer);
        if let Some(rate) = rate
            && rate != self.rate
        {
            self.rate = rate;
            let fft = spectrum::window_len(rate);
            let rest = self.legend.split_once(" · ").map_or("", |(_, rest)| rest);
            self.legend = format!("FFT {fft} · {rest}").into();
        }
        let wide = width > 0.;
        let peaks = wide && paint::uses_peaks(self.style);
        let zones = wide && paint::shows_detail(self.style);
        self.analyzer.update_with(rate, seconds, zones, peaks);
        let ridges = wide && self.style.is_wavetrain();
        if ridges {
            self.wavetrain.push_frame(
                self.analyzer.frequencies(),
                self.analyzer.levels(),
                paint::bar_range(self.style, self.gain.db()),
                seconds,
            );
        }
        if zones && self.text_age >= TEXT_REFRESH {
            self.text_age = 0.;
            for (zone, text) in self.zone_text.iter_mut().enumerate() {
                let level = self.analyzer.zone_level(zone);
                *text = if level < -90. {
                    SharedString::new_static("—")
                } else {
                    paint::db_value(level).into()
                };
            }
        }
        rate.is_some()
            || !self.analyzer.is_settled(peaks)
            || (ridges && !self.wavetrain.is_settled())
    }

    /// Draw into [`Visual::mesh`]. `touch` is where a finger asks for a reading.
    pub fn draw(
        &mut self,
        picture: Picture,
        width: f32,
        height: f32,
        density: f32,
        touch: Option<f32>,
    ) {
        let mut mesh = std::mem::take(&mut self.mesh);
        mesh.clear(density);
        let bounds = Bounds::new(point(0., 0.), size(width, height));
        let accent = self.palette.accent;
        let ends = (accent, self.palette.signal.opacity(0.7));
        match picture {
            Picture::Spectrum => {
                self.readout = touch
                    .filter(|_| paint::shows_readout(self.style))
                    .and_then(|x| paint::hover_index(self.style, width, height, x, &self.analyzer))
                    .map(|index| {
                        let hz = self.analyzer.frequencies()[index];
                        let db = self.analyzer.levels()[index];
                        (index, paint::readout_text(self.style, hz, db))
                    });
                let frame = Frame {
                    analyzer: &self.analyzer,
                    wavetrain: &self.wavetrain,
                    gain_db: self.gain.db(),
                    style: self.style,
                    palette: self.palette,
                    cover_luma: self.cover_luma,
                    hovered: touch.is_some(),
                    reduce_motion: self.still,
                    sweep_phase: (self.clock / SWEEP_SECONDS).fract(),
                    readout: self.readout.as_ref().map(|(index, text)| (*index, text)),
                    zone_text: &self.zone_text,
                    legend: &self.legend,
                };
                paint::draw(&frame, bounds, &mut mesh);
            }
            Picture::LiveWave => playlist_waveform::paint_live(
                &self.analyzer,
                self.clock * std::f32::consts::TAU / SWEEP_SECONDS,
                bounds,
                ends,
                &mut mesh,
            ),
            Picture::RestingWave => {
                playlist_waveform::paint_settled(true, bounds, ends, &mut mesh);
            }
        }
        self.mesh = mesh;
    }

    /// The next frame of the 3D cover, see [`Art::frame`].
    pub fn art(
        &mut self,
        style: CoverArt3DStyle,
        seconds: f32,
        playing: bool,
        size: u32,
    ) -> (&[f32], i32) {
        let around = Surroundings {
            analyzer: &self.analyzer,
            accent: self.primary,
            is_dark: self.palette.is_dark,
            still: self.still,
        };
        let art = self.art.get_or_insert_with(|| Art::new(style));
        art.frame(style, around, seconds, playing, size)
    }

    pub fn touch_art(&mut self, touch: Touch) {
        if let Some(art) = &mut self.art {
            art.touch(touch);
        }
    }

    /// The 3D cover is no longer to be seen.
    pub fn drop_art(&mut self) {
        self.art = None;
    }

    /// The theme's own colour, and whether it is a dark one.
    pub fn colors(&self) -> (Hsla, bool) {
        (self.primary, self.palette.is_dark)
    }

    /// The glow for a screen of `width` by `height`, in a picture `columns` wide that is then
    /// stretched over it: soft shapes need no more. Colours are premultiplied by nothing.
    pub fn glow(&mut self, width: f32, height: f32, columns: usize, out: &mut [i32]) {
        out.fill(0);
        let rows = out.len() / columns.max(1);
        if rows == 0 || width < 1. {
            return;
        }
        let (blur, strength) = self.backdrop;
        let shape = backdrop::shape(self.style);
        paint::fold_bars_into(
            self.analyzer.frequencies(),
            self.analyzer.levels(),
            paint::bar_range(self.style, self.gain.db()),
            backdrop::bar_count(shape, width, blur),
            &mut self.bars,
        );
        if shape != backdrop::Shape::Radial {
            paint::monstercat_filter(&mut self.bars, 1.5);
        }
        backdrop::glows_into(shape, &self.bars, width, height, blur, &mut self.glows);
        let mut sums = vec![[0f32; 4]; columns * rows];
        let profile = |low: f32, length: f32, cells: usize, cell: f32| -> Vec<f32> {
            (0..cells)
                .map(|i| {
                    let at = (i as f32 + 0.5) * cell;
                    let edge = |d: f32| 1. / (1. + (-1.7 * d / blur.max(1.)).exp());
                    edge(at - low) * edge(low + length - at)
                })
                .collect()
        };
        for &glow in &self.glows {
            let accent = self.palette.accent;
            let tint =
                backdrop::glow_color(self.style, self.color, accent, self.palette.signal, glow);
            let tint = look::color::Rgba::from(tint);
            let alpha = strength * (0.4 + 0.6 * glow.level);
            let across = profile(glow.x, glow.w, columns, width / columns as f32);
            let down = profile(glow.y, glow.h, rows, height / rows as f32);
            for (row, dy) in sums.chunks_exact_mut(columns).zip(&down) {
                if dy * alpha < 0.002 {
                    continue;
                }
                for (sum, dx) in row.iter_mut().zip(&across) {
                    // Each over what is there, as shadows drawn one after the other.
                    let a = alpha * dx * dy;
                    for (channel, value) in sum.iter_mut().zip([tint.r, tint.g, tint.b, 1.]) {
                        *channel = *channel * (1. - a) + value * a;
                    }
                }
            }
        }
        for (pixel, [r, g, b, a]) in out.iter_mut().zip(sums) {
            let part = |value: f32| ((value / a.max(0.001)).clamp(0., 1.) * 255.) as u32;
            let argb = (((a * 255.) as u32) << 24) | (part(r) << 16) | (part(g) << 8) | part(b);
            *pixel = argb as i32;
        }
    }
}
