use std::time::{Duration, Instant};

use audio_engine::EngineEvent;
use gpui::{
    Bounds, ClickEvent, Context, Hsla, InteractiveElement, IntoElement, ParentElement, Render,
    StatefulInteractiveElement, Styled, Subscription, Window, canvas, div, point,
    prelude::FluentBuilder, px, svg,
};
use gpui_component::tooltip::Tooltip;
use ui_components::cyber;

use crate::theme_colors::Colors;

use crate::localization::tr;
use crate::services::Services;

struct PlayButtonState {
    is_playing: bool,
    is_buffering: bool,
}

const EQ_PERIOD: Duration = Duration::from_millis(900);
const EQ_BARS: usize = 4;
const EQ_BAR_W: f32 = 3.;
const EQ_GAP: f32 = 2.5;
const EQ_MIN_H: f32 = 5.;
const EQ_MAX_H: f32 = 18.;
const EQ_PHASE_STEP: f32 = 0.22;

fn equalizer_loader(elapsed: f32, color: Hsla, squared: bool) -> impl IntoElement {
    let phase = elapsed / EQ_PERIOD.as_secs_f32();
    div()
        .flex()
        .items_center()
        .gap(px(EQ_GAP))
        .h(px(EQ_MAX_H))
        .children((0..EQ_BARS).map(|i| {
            let wave = (std::f32::consts::TAU * (phase - i as f32 * EQ_PHASE_STEP)).sin();
            let h = EQ_MIN_H + (EQ_MAX_H - EQ_MIN_H) * (0.5 + 0.5 * wave);
            div()
                .w(px(EQ_BAR_W))
                .h(px(h))
                .when(!squared, |d| d.rounded(px(EQ_BAR_W / 2.)))
                .bg(color)
        }))
}

pub struct PlayButton {
    state: PlayButtonState,
    hovered: bool,
    loader_epoch: Instant,
    _subscription: Subscription,
}

impl PlayButton {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let engine_event_bus = cx.global::<Services>().engine_event_bus.clone();

        // The engine emits these when a fade completes; they are authoritative
        // and reconcile the optimistic icon set in `on_click`.
        let subscription =
            cx.subscribe(
                &engine_event_bus,
                |this, _, event: &EngineEvent, cx| match event {
                    EngineEvent::Playing => {
                        this.state.is_playing = true;
                        cx.notify();
                    }
                    EngineEvent::Paused => {
                        this.state.is_playing = false;
                        cx.notify();
                    }
                    EngineEvent::TrackEnded | EngineEvent::Stopped => {
                        this.state.is_playing = false;
                        cx.notify();
                    }
                    EngineEvent::Buffering(buffering) => {
                        this.state.is_buffering = *buffering;
                        cx.notify();
                    }
                    _ => {}
                },
            );

        let services = cx.global::<Services>();
        let is_playing = services
            .is_playing
            .load(std::sync::atomic::Ordering::Relaxed);
        let is_buffering = services
            .is_buffering
            .load(std::sync::atomic::Ordering::Relaxed);

        Self {
            state: PlayButtonState {
                is_playing,
                is_buffering,
            },
            hovered: false,
            loader_epoch: Instant::now(),
            _subscription: subscription,
        }
    }

    fn on_click(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(playing) = crate::services::toggle_play_pause(cx) {
            self.state.is_playing = playing;
            cx.notify();
        }
    }
}

impl Render for PlayButton {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let icon_path: &str = if !self.state.is_playing {
            "icons/play.svg"
        } else {
            "icons/pause.svg"
        };

        let tooltip_text = if !self.state.is_playing {
            tr().play.clone()
        } else {
            tr().pause.clone()
        };

        if let Some(c) = cyber::chrome(cx) {
            let hovered = self.hovered;
            let (plate_fill, icon_fg, sliver_color) = if c.is_dark {
                if hovered {
                    (c.yellow, c.yellow_ink, c.primary)
                } else {
                    (c.primary, c.primary_fg, c.signal)
                }
            } else if hovered {
                (c.primary_hover, c.primary_fg, c.signal)
            } else {
                (c.primary, c.primary_fg, c.signal.opacity(0.9))
            };
            let ghost_color = (c.is_dark && hovered).then_some(c.primary.opacity(0.6));
            let glow_color = c
                .is_dark
                .then_some(if hovered { c.yellow } else { c.primary });

            return div()
                .id("play_button")
                .relative()
                .cursor_pointer()
                .size(px(36.))
                .flex()
                .items_center()
                .justify_center()
                .on_hover(cx.listener(|this, &hovered, _, cx| {
                    if this.hovered != hovered {
                        this.hovered = hovered;
                        cx.notify();
                    }
                }))
                .tooltip(move |window, cx| Tooltip::new(tooltip_text.clone()).build(window, cx))
                .on_click(cx.listener(PlayButton::on_click))
                .child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, (), window, _| {
                            if let Some(glow) = glow_color {
                                cyber::paint_chamfer_glow(bounds, 7., 5., glow, window);
                            }
                            if let Some(ghost) = ghost_color {
                                let shifted = Bounds::new(
                                    point(bounds.origin.x - px(2.), bounds.origin.y + px(1.5)),
                                    bounds.size,
                                );
                                cyber::paint_chamfer(
                                    shifted,
                                    cyber::ChamferStyle {
                                        cut_tr: 7.,
                                        cut_bl: 5.,
                                        fill: ghost,
                                        border: None,
                                    },
                                    window,
                                );
                            }
                            cyber::paint_chamfer(
                                bounds,
                                cyber::ChamferStyle {
                                    cut_tr: 7.,
                                    cut_bl: 5.,
                                    fill: plate_fill,
                                    border: (!c.is_dark)
                                        .then_some((1., c.yellow_ink.opacity(0.35))),
                                },
                                window,
                            );
                            cyber::paint_chamfer_sliver(bounds, 7., 1.5, 2.2, sliver_color, window);
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
                .when(self.state.is_buffering, |this| {
                    window.request_animation_frame();
                    let elapsed = self.loader_epoch.elapsed().as_secs_f32();
                    this.child(
                        div()
                            .relative()
                            .child(equalizer_loader(elapsed, icon_fg, true)),
                    )
                })
                .when(!self.state.is_buffering, |this| {
                    this.child(
                        div()
                            .relative()
                            .child(svg().path(icon_path).size(px(28.)).text_color(icon_fg)),
                    )
                });
        }

        div()
            .id("play_button")
            .cursor_pointer()
            .size(px(36.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(Colors::primary(cx))
            .hover(|style| style.bg(Colors::primary_hover(cx)))
            .tooltip(move |window, cx| Tooltip::new(tooltip_text.clone()).build(window, cx))
            .on_click(cx.listener(PlayButton::on_click))
            .when(self.state.is_buffering, |this| {
                window.request_animation_frame();
                let elapsed = self.loader_epoch.elapsed().as_secs_f32();
                let color = Colors::primary_foreground(cx);
                this.child(equalizer_loader(elapsed, color, false))
            })
            .when(!self.state.is_buffering, |this| {
                this.child(
                    svg()
                        .path(icon_path)
                        .size(px(30.))
                        .text_color(Colors::primary_foreground(cx)),
                )
            })
    }
}
