//! Interactive 3D song art GPUI view.
//!
//! Renders the album artwork onto a tactile, spin-able 3D object (CD Jewel Case,
//! Vinyl Record, Floppy Disk, 3D Cube, or Cassette Tape) that pulses in real
//! time to the song's beat via [`SpectrumView`]'s live FFT analyzer.
//!
//! Frames are rendered at the physical resolution of the stage on the GPU, or on the
//! CPU when there is none (see [`Art3DRenderer`]). Carefully frees every replaced `RenderImage` via [`drop_atlas_tile`] so
//! GPUI's texture atlas stays O(1), and goes completely idle (0 Hz) whenever
//! paused and settled.

use std::sync::Arc;
use std::time::{Duration, Instant};

use ::cover_art_3d::beat::BeatEnvelope;
use ::cover_art_3d::physics::Art3DPhysics;
use ::cover_art_3d::scene::{RenderScene, target_size};
use ::cover_art_3d::{Art3DRenderer, CoverTexture, Warmup};
use gpui::prelude::FluentBuilder;
use gpui::{
    App, AppContext, Context, DispatchPhase, Entity, Hsla, ImageId, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Render,
    RenderImage, ScrollDelta, ScrollEvent, SharedString, StatefulInteractiveElement, Styled,
    StyledImage, Subscription, Task, Window, canvas, div, img, px, svg,
};
use gpui_component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_component::{ActiveTheme, h_flex, tooltip::Tooltip};

use crate::cover_art_cache::drop_atlas_tile;
use crate::frame_grid;
use crate::settings_store::{CoverArt3DStyle, SettingsStore, notify_save_error};
use crate::spectrum_view::SpectrumView;
use crate::theme_colors::Colors;

const FRAME_PERIOD_ACTIVE: Duration = frame_grid::FAST; // 60 fps
const FRAME_PERIOD_REDUCED: Duration = frame_grid::SLOWEST; // 15 fps

/// Covers up to this size are filtered without leaving the main thread.
const THUMBNAIL_SIDE: i32 = 400;

#[derive(Clone, Copy, PartialEq, Eq)]
struct RenderKey {
    style: CoverArt3DStyle,
    yaw: i32,
    pitch: i32,
    roll: i32,
    spin: i32,
    zoom: i32,
    beat: i32,
    is_dark: bool,
    size: u32,
    accent: [u8; 3],
    cover_revision: u64,
}

fn cover_texture(image: &RenderImage) -> Option<CoverTexture> {
    let size = image.size(0);
    let side = |v: i32| u32::try_from(v).unwrap_or(0);
    CoverTexture::from_bgra(image.as_bytes(0)?, side(size.width.0), side(size.height.0))
}

/// Callers must free previous frames with [`drop_atlas_tile`].
fn frame_image(pixels: Vec<u8>, size: u32) -> Option<Arc<RenderImage>> {
    // `RenderImage` carries BGRA in an RGBA container.
    let buffer = image::RgbaImage::from_raw(size, size, pixels)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
}

fn srgb(color: Hsla) -> [f32; 3] {
    let rgb = color.to_rgb();
    [rgb.r, rgb.g, rgb.b]
}

pub struct CoverArt3DView {
    spectrum: Entity<SpectrumView>,
    style: CoverArt3DStyle,
    physics: Art3DPhysics,
    beat: BeatEnvelope,
    renderer: Art3DRenderer,
    /// Opening the GPU takes a moment, so it happens once, off the main thread,
    /// the first time the object is shown.
    gpu_task: Option<Task<()>>,
    cover_tex: CoverTexture,
    cover_source: Option<ImageId>,
    cover_revision: u64,
    cover_task: Option<Task<()>>,
    /// Side of the square stage in logical pixels.
    stage_side: f32,
    rendered_frame: Option<Arc<RenderImage>>,
    last_render_key: Option<RenderKey>,
    active: bool,
    enabled: bool,
    is_playing: bool,
    hovered: bool,
    last_drag_pos: Option<(f32, f32, Instant)>,
    last_tick: Instant,
    consumer_registered: bool,
    anim_task: Option<Task<()>>,
    _settings_sub: Subscription,
    _release_sub: Subscription,
}

impl CoverArt3DView {
    pub fn new(spectrum: Entity<SpectrumView>, cx: &mut Context<Self>) -> Self {
        let store = cx.global::<SettingsStore>();
        let enabled = store.cover_art_3d_enabled();
        let style = store.cover_art_3d_style();
        let accent = Colors::primary(cx);
        let is_dark = cx.theme().mode.is_dark();

        let settings_sub = cx.observe_global::<SettingsStore>(|this: &mut Self, cx| {
            let store = cx.global::<SettingsStore>();
            let next_enabled = store.cover_art_3d_enabled();
            let next_style = store.cover_art_3d_style();
            let mut changed = false;
            if this.enabled != next_enabled {
                this.enabled = next_enabled;
                if !next_enabled {
                    this.release_frame(cx);
                    this.beat.reset();
                } else {
                    this.physics.trigger_reset(next_style);
                }
                changed = true;
            }
            if this.style != next_style {
                this.style = next_style;
                this.physics.trigger_reset(next_style);
                this.last_render_key = None;
                changed = true;
            }
            if changed {
                this.sync_runtime(cx);
                cx.notify();
            }
        });

        let id = cx.entity_id();
        let spec_for_release = spectrum.clone();
        let release_sub = cx.on_release(move |this: &mut Self, cx: &mut App| {
            if let Some(frame) = this.rendered_frame.take() {
                drop_atlas_tile(frame, cx);
            }
            if this.consumer_registered {
                spec_for_release.update(cx, |s, cx| s.set_consumer(id, None, cx));
            }
        });

        Self {
            spectrum,
            style,
            physics: Art3DPhysics::new(style),
            beat: BeatEnvelope::new(),
            renderer: Art3DRenderer::default(),
            gpu_task: None,
            cover_tex: CoverTexture::fallback(srgb(accent), is_dark),
            cover_source: None,
            cover_revision: 0,
            cover_task: None,
            stage_side: 0.0,
            rendered_frame: None,
            last_render_key: None,
            active: false,
            enabled,
            is_playing: false,
            hovered: false,
            last_drag_pos: None,
            last_tick: Instant::now(),
            consumer_registered: false,
            anim_task: None,
            _settings_sub: settings_sub,
            _release_sub: release_sub,
        }
    }

    /// Side of the square stage in logical pixels; sets the render resolution.
    pub fn set_stage_side(&mut self, side: f32) {
        self.stage_side = side;
    }

    pub fn sync_state(
        &mut self,
        active: bool,
        is_playing: bool,
        cover: Option<&Arc<RenderImage>>,
        cx: &mut Context<Self>,
    ) {
        let mut changed = false;
        if self.active != active {
            self.active = active;
            if !active {
                self.physics.end_drag();
                self.last_drag_pos = None;
                self.beat.reset();
                self.release_frame(cx);
            }
            changed = true;
        }
        if self.is_playing != is_playing {
            self.is_playing = is_playing;
            changed = true;
        }

        if self.active && self.enabled {
            self.start_gpu(cx);
            if self.cover_source != cover.map(|image| image.id) {
                self.load_cover(cover.cloned(), cx);
                changed = true;
            }
        }

        if changed {
            self.sync_runtime(cx);
        }
    }

    fn start_gpu(&mut self, cx: &mut Context<Self>) {
        if self.gpu_task.is_some() {
            return;
        }
        let warmup = cx.background_spawn(async { Warmup::run() });
        self.gpu_task = Some(cx.spawn(async move |this, cx| {
            let warmup = warmup.await;
            let _ = this.update(cx, |this, cx| {
                this.renderer.adopt(warmup);
                this.last_render_key = None;
                cx.notify();
            });
        }));
    }

    /// Filter the artwork into a mipmapped texture in the background, keeping the
    /// previous one on the object until it is ready.
    fn load_cover(&mut self, cover: Option<Arc<RenderImage>>, cx: &mut Context<Self>) {
        self.cover_source = cover.as_ref().map(|image| image.id);
        self.cover_task = None;
        let Some(image) = cover else {
            let is_dark = cx.theme().mode.is_dark();
            self.set_cover(CoverTexture::fallback(srgb(Colors::primary(cx)), is_dark));
            return;
        };
        // Thumbnails are cheap enough to swap in with the track change itself.
        let size = image.size(0);
        if size.width.0.max(size.height.0) <= THUMBNAIL_SIDE
            && let Some(texture) = cover_texture(&image)
        {
            self.set_cover(texture);
            return;
        }
        let filtering = cx.background_spawn(async move { cover_texture(&image) });
        self.cover_task = Some(cx.spawn(async move |this, cx| {
            let texture = filtering.await;
            let _ =
                this.update(cx, |this, cx| {
                    this.cover_task = None;
                    let is_dark = cx.theme().mode.is_dark();
                    this.set_cover(texture.unwrap_or_else(|| {
                        CoverTexture::fallback(srgb(Colors::primary(cx)), is_dark)
                    }));
                    cx.notify();
                });
        }));
    }

    fn set_cover(&mut self, texture: CoverTexture) {
        self.cover_tex = texture;
        self.cover_revision += 1;
    }

    fn release_frame(&mut self, cx: &mut App) {
        self.renderer.hide();
        if let Some(old) = self.rendered_frame.take() {
            drop_atlas_tile(old, cx);
        }
        self.last_render_key = None;
    }

    fn needs_live_loop(&self) -> bool {
        self.active
            && self.enabled
            && (self.is_playing || self.physics.is_moving() || self.beat.is_active())
    }

    fn sync_runtime(&mut self, cx: &mut Context<Self>) {
        let want_consumer = self.active && self.enabled && self.is_playing;
        if want_consumer != self.consumer_registered {
            self.consumer_registered = want_consumer;
            let id = cx.entity_id();
            self.spectrum.update(cx, |s, cx| {
                s.set_consumer(id, want_consumer.then_some(0.), cx)
            });
        }

        let want_loop = self.needs_live_loop();
        if want_loop && self.anim_task.is_none() {
            self.last_tick = Instant::now();
            self.anim_task = Some(cx.spawn(async move |this, cx| {
                loop {
                    let Ok(Some(wait)) = this.update(cx, |view, cx| view.tick(cx)) else {
                        return;
                    };
                    cx.background_executor().timer(wait).await;
                }
            }));
        } else if !want_loop {
            self.anim_task = None;
        }
    }

    fn tick(&mut self, cx: &mut Context<Self>) -> Option<Duration> {
        if !self.needs_live_loop() {
            self.anim_task = None;
            // One last frame at rest, where the CPU renderer sharpens up.
            cx.notify();
            return None;
        }
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f32();
        self.last_tick = now;

        {
            let spec = self.spectrum.read(cx);
            let analyzer = spec.analyzer();
            self.beat.update(
                analyzer.frequencies(),
                analyzer.levels(),
                dt,
                self.is_playing,
            );
        }
        self.physics.step(
            dt,
            self.style,
            self.is_playing,
            cx.reduce_motion(),
            self.beat.pulse(),
        );
        cx.notify();

        let period = if cx.reduce_motion() {
            FRAME_PERIOD_REDUCED
        } else {
            FRAME_PERIOD_ACTIVE
        };
        Some(frame_grid::wait(period, Duration::ZERO))
    }

    fn ensure_rendered_frame(
        &mut self,
        scale_factor: f32,
        cx: &mut Context<Self>,
    ) -> Option<Arc<RenderImage>> {
        // Wait for the very first artwork instead of flashing the placeholder.
        let no_cover_yet = self.cover_revision == 0 && self.cover_task.is_some();
        if !self.active || !self.enabled || no_cover_yet {
            return None;
        }
        let accent = srgb(Colors::primary(cx));
        let is_dark = cx.theme().mode.is_dark();
        let reduce_motion = cx.reduce_motion();
        let beat_pulse = if reduce_motion {
            0.0
        } else {
            self.beat.pulse()
        };
        let bass_level = if reduce_motion {
            0.0
        } else {
            self.beat.bass_level()
        };
        let (yaw, pitch, roll) =
            self.physics
                .effective_pose(self.style, self.is_playing, reduce_motion, beat_pulse);

        let wanted = target_size(self.stage_side, scale_factor);
        let size = self.renderer.frame_size(wanted, self.needs_live_loop());
        // Steps well below a pixel of movement at the largest frame size.
        let step = |v: f32| (v * 2000.0).round() as i32;
        let key = RenderKey {
            style: self.style,
            yaw: step(yaw),
            pitch: step(pitch),
            roll: step(roll),
            spin: step(self.physics.spin_angle),
            zoom: step(self.physics.zoom),
            beat: (beat_pulse * 400.0).round() as i32,
            is_dark,
            size,
            accent: accent.map(|c| (c * 255.0).round() as u8),
            cover_revision: self.cover_revision,
        };

        if self.rendered_frame.is_none() || self.last_render_key != Some(key) {
            let scene = RenderScene {
                style: self.style,
                yaw,
                pitch,
                roll,
                spin_angle: self.physics.spin_angle,
                zoom: self.physics.zoom,
                beat_pulse,
                bass_level,
                accent,
                is_dark,
            };
            let pixels = self.renderer.render_pixels(&scene, &self.cover_tex, size);
            let next = frame_image(pixels, size)?;
            if let Some(old) = self.rendered_frame.replace(next) {
                drop_atlas_tile(old, cx);
            }
            self.last_render_key = Some(key);
        }
        self.rendered_frame.clone()
    }

    fn on_drag_start(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        if event.click_count >= 2 {
            self.physics.trigger_reset(self.style);
            self.last_drag_pos = None;
            self.sync_runtime(cx);
            cx.notify();
            return;
        }
        self.physics.begin_drag();
        self.last_drag_pos = Some((
            f32::from(event.position.x),
            f32::from(event.position.y),
            Instant::now(),
        ));
        self.sync_runtime(cx);
        cx.notify();
    }

    fn on_drag_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.physics.dragging {
            return;
        }
        let now = Instant::now();
        let x = f32::from(event.position.x);
        let y = f32::from(event.position.y);
        if let Some((lx, ly, lt)) = self.last_drag_pos {
            let dt = now.duration_since(lt).as_secs_f32();
            self.physics.drag_delta(x - lx, y - ly, dt);
        }
        self.last_drag_pos = Some((x, y, now));
        cx.notify();
    }

    fn on_drag_end(&mut self, cx: &mut Context<Self>) {
        if !self.physics.dragging {
            return;
        }
        self.physics.end_drag();
        self.last_drag_pos = None;
        self.sync_runtime(cx);
        cx.notify();
    }

    fn on_scroll(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let (dx, dy) = match event.delta {
            ScrollDelta::Pixels(p) => (f32::from(p.x) * 0.25, f32::from(p.y) * 0.25),
            ScrollDelta::Lines(l) => (l.x * 6.0, l.y * 6.0),
        };
        self.physics.scroll_impulse(dx, dy);
        self.sync_runtime(cx);
        cx.notify();
    }
}

impl Render for CoverArt3DView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let frame = self.ensure_rendered_frame(window.scale_factor(), cx);
        let style = self.style;
        let hovered = self.hovered;
        let dragging = self.physics.dragging;
        let entity_for_window = cx.entity();
        let entity_for_menu = cx.entity();

        let pill_bg = Colors::popover(cx).opacity(0.84);
        let pill_fg = Colors::popover_foreground(cx);
        let pill_border = Colors::border(cx).opacity(0.7);
        let accent = Colors::primary(cx);
        let hover_bg = Colors::accent(cx);

        let root = div()
            .id("cover_art_3d_stage")
            .relative()
            .size_full()
            .cursor(if dragging {
                gpui::CursorStyle::ClosedHand
            } else {
                gpui::CursorStyle::OpenHand
            })
            .on_hover(cx.listener(|this, &hovered, _, cx| {
                if this.hovered != hovered {
                    this.hovered = hovered;
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.on_drag_start(event, cx);
                }),
            )
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                cx.stop_propagation();
                this.on_scroll(event, cx);
            }))
            .when_some(frame, |d, frame_img| {
                d.child(
                    img(frame_img)
                        .size_full()
                        .object_fit(gpui::ObjectFit::Contain),
                )
            })
            // Capture window-level mouse move & release while dragging so fast spins
            // never lose tracking if the cursor leaves the cover bounding box.
            .child(
                canvas(
                    |_, _, _| {},
                    move |_, (), window, _| {
                        let drag_move_entity = entity_for_window.clone();
                        window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture
                                && drag_move_entity.read(cx).physics.dragging
                            {
                                drag_move_entity.update(cx, |this, cx| this.on_drag_move(e, cx));
                            }
                        });
                        let drag_up_entity = entity_for_window.clone();
                        window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture
                                && e.button == MouseButton::Left
                                && drag_up_entity.read(cx).physics.dragging
                            {
                                drag_up_entity.update(cx, |this, cx| this.on_drag_end(cx));
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
            // Subtle hover controls pill for effortless switching / reset / disabling.
            .when(hovered && !dragging, |d| {
                d.child(
                    h_flex()
                        .id("cover_3d_hover_pill")
                        .absolute()
                        .bottom(px(8.))
                        .right(px(8.))
                        .px_2()
                        .py(px(4.))
                        .gap_1p5()
                        .items_center()
                        .rounded_full()
                        .bg(pill_bg)
                        .border_1()
                        .border_color(pill_border)
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .id("cover_3d_cycle")
                                .px_1p5()
                                .py(px(2.))
                                .rounded_full()
                                .text_xs()
                                .text_color(pill_fg)
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover_bg))
                                .tooltip(|window, cx| {
                                    Tooltip::new(
                                        "Switch 3D object (drag to spin, double-click to reset)",
                                    )
                                    .build(window, cx)
                                })
                                .on_click(move |_, _, cx| {
                                    let next = style.next();
                                    if let Err(e) = cx
                                        .global_mut::<SettingsStore>()
                                        .set_cover_art_3d_style(next)
                                    {
                                        notify_save_error(cx, e);
                                    }
                                })
                                .child(SharedString::new_static(style.label())),
                        )
                        .child(
                            div()
                                .id("cover_3d_reset")
                                .size(px(22.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover_bg))
                                .tooltip(|window, cx| {
                                    Tooltip::new("Reset 3D angle").build(window, cx)
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.physics.trigger_reset(this.style);
                                    this.sync_runtime(cx);
                                    cx.notify();
                                }))
                                .child(
                                    svg()
                                        .path("icons/refresh.svg")
                                        .size(px(12.))
                                        .text_color(accent),
                                ),
                        )
                        .child(
                            div()
                                .id("cover_3d_disable")
                                .size(px(22.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover_bg))
                                .tooltip(|window, cx| {
                                    Tooltip::new("Switch back to 2D artwork").build(window, cx)
                                })
                                .on_click(|_, _, cx| {
                                    if let Err(e) = cx
                                        .global_mut::<SettingsStore>()
                                        .set_cover_art_3d_enabled(false)
                                    {
                                        notify_save_error(cx, e);
                                    }
                                })
                                .child(
                                    svg()
                                        .path("icons/s1-x.svg")
                                        .size(px(12.))
                                        .text_color(pill_fg),
                                ),
                        ),
                )
            });

        root.context_menu(move |menu, _window, cx| {
            let current = cx.global::<SettingsStore>().cover_art_3d_style();
            let mut m = menu.item(PopupMenuItem::new("Disable 3D Song Art").on_click(
                |_, _, cx| {
                    if let Err(e) = cx
                        .global_mut::<SettingsStore>()
                        .set_cover_art_3d_enabled(false)
                    {
                        notify_save_error(cx, e);
                    }
                },
            ));
            m = m.separator();
            for candidate in CoverArt3DStyle::ALL {
                m = m.item(
                    PopupMenuItem::new(SharedString::new_static(candidate.label()))
                        .checked(candidate == current)
                        .on_click(move |_, _, cx| {
                            if let Err(e) = cx
                                .global_mut::<SettingsStore>()
                                .set_cover_art_3d_style(candidate)
                            {
                                notify_save_error(cx, e);
                            }
                        }),
                );
            }
            let reset_entity = entity_for_menu.clone();
            let spin_entity = entity_for_menu.clone();
            m.separator()
                .item(PopupMenuItem::new("Spin!").on_click(move |_, _, cx| {
                    spin_entity.update(cx, |this, cx| {
                        this.physics.flick_spin(9.5);
                        this.sync_runtime(cx);
                        cx.notify();
                    });
                }))
                .item(
                    PopupMenuItem::new("Reset 3D Angle").on_click(move |_, _, cx| {
                        reset_entity.update(cx, |this, cx| {
                            this.physics.trigger_reset(this.style);
                            this.sync_runtime(cx);
                            cx.notify();
                        });
                    }),
                )
                .separator()
                .item(
                    PopupMenuItem::new("Detect Chords & Notes (MIDI)…").on_click(
                        |_, window, cx| {
                            window.dispatch_action(Box::new(crate::tools::OpenChordDetector), cx);
                        },
                    ),
                )
        })
    }
}
