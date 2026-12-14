use gpui::{
    AppContext, Bounds, Context, DispatchPhase, DragMoveEvent, Empty, EntityId, EventEmitter,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, Pixels, Point, Render, StatefulInteractiveElement, Styled, Window, canvas, div,
    fill, point, prelude::FluentBuilder, px, relative, rems, size,
};
use gpui_component::ActiveTheme;

use crate::cyber;

/// Empty entity used as GPUI drag payload.
/// GPUI requires a draggable entity type; this invisible Render impl satisfies that.
#[derive(Clone)]
struct DragSlider(EntityId);

impl Render for DragSlider {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// Event emitted by the slider when its value changes.
pub enum SliderEvent {
    Change(f32),
}

/// Custom horizontal slider with two modes:
///
/// - `live_update = true` (default): emits `Change` on every position change (volume slider)
/// - `live_update = false`: moves visually during drag, emits `Change` only on release (track seek)
pub struct Slider {
    value: f32,
    min: f32,
    max: f32,
    step: f32,
    track_bounds: Bounds<Pixels>,
    vertical: bool,
    live_update: bool,
    interacting: bool,
    disabled: bool,
    hovered: bool,
    hover_value: Option<f32>,
    tooltip_formatter: Option<Box<dyn Fn(f32) -> String>>,
}

impl Slider {
    pub fn new(_cx: &mut Context<Self>) -> Self {
        Self {
            value: 0.0,
            min: 0.0,
            max: 1.0,
            step: 0.01,
            track_bounds: Bounds::default(),
            vertical: false,
            live_update: true,
            interacting: false,
            disabled: false,
            hovered: false,
            hover_value: None,
            tooltip_formatter: None,
        }
    }

    pub fn default_value(mut self, value: f32) -> Self {
        self.value = value.clamp(self.min, self.max);
        self
    }

    pub fn min(mut self, min: f32) -> Self {
        self.min = min;
        self
    }

    pub fn max(mut self, max: f32) -> Self {
        self.max = max;
        self
    }

    pub fn step(mut self, step: f32) -> Self {
        self.step = step;
        self
    }

    pub fn live_update(mut self, live_update: bool) -> Self {
        self.live_update = live_update;
        self
    }

    pub fn vertical(mut self, vertical: bool) -> Self {
        self.vertical = vertical;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn set_disabled(&mut self, disabled: bool, cx: &mut Context<Self>) {
        if self.disabled == disabled {
            return;
        }
        self.disabled = disabled;
        cx.notify();
    }

    pub fn set_value(&mut self, value: f32, cx: &mut Context<Self>) {
        let new_value = value.clamp(self.min, self.max);
        if new_value != self.value {
            self.value = new_value;
            cx.emit(SliderEvent::Change(self.value));
            cx.notify();
        }
    }

    pub fn set_value_silent(&mut self, value: f32, cx: &mut Context<Self>) {
        let new_value = value.clamp(self.min, self.max);
        if new_value != self.value {
            self.value = new_value;
            cx.notify();
        }
    }

    pub fn value(&self) -> f32 {
        self.value
    }

    pub fn is_interacting(&self) -> bool {
        self.interacting
    }

    pub fn tooltip_formatter(mut self, f: Box<dyn Fn(f32) -> String>) -> Self {
        self.tooltip_formatter = Some(f);
        self
    }

    pub fn set_tooltip_formatter(
        &mut self,
        f: Option<Box<dyn Fn(f32) -> String>>,
        cx: &mut Context<Self>,
    ) {
        self.tooltip_formatter = f;
        cx.notify();
    }

    pub fn hover_value(&self) -> Option<f32> {
        self.hover_value
    }

    /// Compute slider value at a given mouse position without mutating state.
    fn compute_value_at_position(&self, position: Point<Pixels>) -> Option<f32> {
        let percentage = if self.vertical {
            let height = self.track_bounds.size.height;
            if height <= px(0.) {
                return None;
            }
            let offset_y = position.y - self.track_bounds.top();
            1.0 - (offset_y / height).clamp(0.0, 1.0)
        } else {
            let width = self.track_bounds.size.width;
            if width <= px(0.) {
                return None;
            }
            let offset_x = position.x - self.track_bounds.left();
            (offset_x / width).clamp(0.0, 1.0)
        };
        let raw_value = self.min + percentage * (self.max - self.min);
        let stepped = (raw_value / self.step).round() * self.step;
        Some(stepped.clamp(self.min, self.max))
    }

    /// Update value from mouse position. Returns true if value changed.
    /// Caller decides whether to emit `SliderEvent::Change` based on `live_update`.
    fn set_value_from_position(&mut self, position: Point<Pixels>) -> bool {
        if let Some(new_value) = self.compute_value_at_position(position)
            && new_value != self.value
        {
            self.value = new_value;
            return true;
        }
        false
    }

    /// End the current interaction. Emits `Change` in `live_update = false` mode.
    /// Guarded by `interacting` flag — safe to call from multiple handlers (deduplication).
    fn end_interaction(&mut self, release_position: Point<Pixels>, cx: &mut Context<Self>) {
        if !self.interacting {
            return;
        }
        self.interacting = false;
        if !self.live_update {
            cx.emit(SliderEvent::Change(self.value));
        }
        if !self.track_bounds.contains(&release_position) {
            self.hover_value = None;
        }
        cx.notify();
    }
}

impl EventEmitter<SliderEvent> for Slider {}

impl Render for Slider {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity_id = cx.entity_id();
        let pct = if self.max > self.min {
            (self.value - self.min) / (self.max - self.min)
        } else {
            0.0
        };

        let show_thumb = !self.disabled && (self.hovered || self.interacting);
        let disabled_opacity = if self.disabled { 0.4 } else { 1.0 };

        let tooltip_info = if self.disabled {
            None
        } else if let Some(hv) = self.hover_value {
            Some(hv)
        } else if self.interacting {
            Some(self.value)
        } else {
            None
        };
        let tooltip_text = tooltip_info.and_then(|v| self.tooltip_formatter.as_ref().map(|f| f(v)));

        let vertical = self.vertical;
        let cyber_chrome = cyber::chrome(cx);
        let hover_pct = tooltip_info.map(|v| {
            if self.max > self.min {
                ((v - self.min) / (self.max - self.min)).clamp(0.0, 1.0)
            } else {
                0.0
            }
        });
        let mono_family = cx.theme().mono_font_family.clone();
        let muted_bg = cx.theme().muted;
        let fg_color = cx.theme().foreground;
        let bg_color = cx.theme().background;

        let track_el = if let Some(c) = cyber_chrome {
            let edge_cap = if c.is_dark { c.yellow } else { c.fg };
            let thumb_bg = if show_thumb { c.signal } else { edge_cap };
            let unfilled_tick = c.border.opacity(if c.is_dark { 0.8 } else { 0.9 });
            let filled_tick = c.primary_fg.opacity(if c.is_dark { 0.55 } else { 0.45 });
            let preview_pct = hover_pct.filter(|_| self.hovered);
            div()
                .relative()
                .bg(muted_bg)
                .border_1()
                .border_color(c.border.opacity(0.65))
                .map(|d| {
                    if vertical {
                        d.h_full().w(px(6.))
                    } else {
                        d.w_full().h(px(6.))
                    }
                })
                .child(div().absolute().bg(c.primary).map(|d| {
                    if vertical {
                        d.w_full().bottom(px(0.)).h(relative(pct))
                    } else {
                        d.h_full().left(px(0.)).w(relative(pct))
                    }
                }))
                .child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, (), window, _| {
                            let span = if vertical {
                                f32::from(bounds.size.height)
                            } else {
                                f32::from(bounds.size.width)
                            };
                            if span < 96. {
                                return;
                            }
                            let steps = if span >= 200. { 10 } else { 5 };
                            for i in 1..steps {
                                let frac = i as f32 / steps as f32;
                                let tick_col = if frac <= pct {
                                    filled_tick
                                } else {
                                    unfilled_tick
                                };
                                if vertical {
                                    let y = bounds.origin.y + bounds.size.height * (1.0 - frac);
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(bounds.origin.x, y),
                                            size(bounds.size.width, px(1.)),
                                        ),
                                        tick_col,
                                    ));
                                } else {
                                    let x = bounds.origin.x + bounds.size.width * frac;
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(x, bounds.origin.y),
                                            size(px(1.), bounds.size.height),
                                        ),
                                        tick_col,
                                    ));
                                }
                            }
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
                .when_some(preview_pct, |d, hp| {
                    d.child(div().absolute().bg(c.signal.opacity(0.9)).map(|el| {
                        if vertical {
                            el.w(px(10.))
                                .h(px(2.))
                                .top(relative(1.0 - hp))
                                .left(px(-3.))
                        } else {
                            el.w(px(2.)).h(px(10.)).left(relative(hp)).top(px(-3.))
                        }
                    }))
                })
                .child(div().absolute().bg(thumb_bg).map(|d| {
                    if vertical {
                        let (tw, th) = if show_thumb { (14., 4.) } else { (8., 2.) };
                        d.w(px(tw))
                            .h(px(th))
                            .top(relative(1.0 - pct))
                            .mt(-px(th * 0.5))
                            .left(px((4. - tw) * 0.5))
                    } else {
                        let (tw, th) = if show_thumb { (4., 14.) } else { (2., 8.) };
                        d.w(px(tw))
                            .h(px(th))
                            .left(relative(pct))
                            .ml(-px(tw * 0.5))
                            .top(px((4. - th) * 0.5))
                    }
                }))
        } else {
            div()
                .relative()
                .rounded_full()
                .bg(muted_bg)
                .map(|d| {
                    if vertical {
                        d.h_full().w(px(4.))
                    } else {
                        d.w_full().h(px(4.))
                    }
                })
                .child(div().absolute().rounded_full().bg(fg_color).map(|d| {
                    if vertical {
                        d.w_full().bottom(px(0.)).h(relative(pct))
                    } else {
                        d.h_full().left(px(0.)).w(relative(pct))
                    }
                }))
                .child(
                    div()
                        .absolute()
                        .size(px(12.))
                        .rounded_full()
                        .bg(fg_color)
                        .opacity(if show_thumb { 1.0 } else { 0.0 })
                        .map(|d| {
                            if vertical {
                                d.top(relative(1.0 - pct)).mt(-px(6.)).left(px(-4.))
                            } else {
                                d.left(relative(pct)).ml(-px(6.)).top(px(-4.))
                            }
                        }),
                )
        };

        let mut element = div()
            .id(("slider-track", entity_id))
            .relative()
            .flex()
            .opacity(disabled_opacity)
            .map(|d| {
                if vertical {
                    d.h_full().w(px(16.)).justify_center()
                } else {
                    d.w_full().h(px(16.)).items_center()
                }
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _window, cx| {
                    if this.disabled {
                        return;
                    }
                    this.interacting = true;
                    if this.set_value_from_position(event.position) {
                        cx.notify();
                    }
                    this.hover_value = this.compute_value_at_position(event.position);
                    if this.live_update {
                        cx.emit(SliderEvent::Change(this.value));
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _window, cx| {
                if this.disabled {
                    this.hover_value = None;
                    cx.notify();
                    return;
                }
                this.hover_value = this.compute_value_at_position(event.position);
                cx.notify();
            }))
            .on_drag(DragSlider(entity_id), move |drag, _, _, cx| {
                cx.new(|_| drag.clone())
            })
            .on_drag_move(
                cx.listener(move |this, e: &DragMoveEvent<DragSlider>, _window, cx| {
                    if this.disabled {
                        return;
                    }
                    if e.drag(cx).0 != entity_id {
                        return;
                    }
                    if this.set_value_from_position(e.event.position) {
                        cx.notify();
                    }
                    this.hover_value = Some(this.value);
                    if this.live_update {
                        cx.emit(SliderEvent::Change(this.value));
                    }
                }),
            )
            // on_drop: fires when drag ends and payload is dropped onto this element.
            // Together with the global capture-phase mouse-up (in canvas below),
            // covers all drag-release scenarios. The `interacting` flag deduplicates.
            .on_drop::<DragSlider>({
                let entity = cx.entity();
                move |_, window, cx| {
                    let position = window.mouse_position();
                    entity.update(cx, |this, cx| this.end_interaction(position, cx));
                }
            })
            .on_hover({
                let entity = cx.entity();
                move |&hovered, _, cx| {
                    entity.update(cx, |this, cx| {
                        this.hovered = hovered;
                        if !hovered {
                            this.hover_value = None;
                        }
                        cx.notify();
                    });
                }
            })
            .child(track_el)
            // Invisible canvas overlay that serves two purposes:
            // 1. Captures the element's rendered bounds (track_bounds) for position-to-value mapping
            // 2. Registers a global capture-phase MouseUp handler every frame (GPUI clears per-frame
            //    listeners). This guarantees we always detect mouse-up, even when a drag is released
            //    outside the element — the same technique Zed's scrollbar uses.
            .child({
                let entity = cx.entity();
                let entity_for_paint = entity.clone();
                canvas(
                    move |bounds, _, cx| {
                        entity.update(cx, |this, _| {
                            this.track_bounds = bounds;
                        });
                    },
                    move |_bounds, _prepaint_result, window, _cx| {
                        window.on_mouse_event({
                            move |event: &MouseUpEvent, phase: DispatchPhase, _window, cx| {
                                if phase != DispatchPhase::Capture {
                                    return;
                                }
                                if event.button != MouseButton::Left {
                                    return;
                                }
                                entity_for_paint.update(cx, |this, cx| {
                                    this.end_interaction(event.position, cx)
                                });
                            }
                        });
                    },
                )
                .absolute()
                .size_full()
            });

        if let Some(text) = tooltip_text {
            let hover_pct = hover_pct.unwrap_or(0.0);
            let tip = if let Some(c) = cyber_chrome {
                let wide = text.len() > 5;
                div()
                    .absolute()
                    .left(relative(hover_pct))
                    .ml(rems(if wide { -2.0 } else { -1.6 }))
                    .top(rems(-1.65))
                    .min_w(rems(if wide { 4.0 } else { 3.2 }))
                    .px(rems(0.45))
                    .h(rems(1.2))
                    .flex()
                    .justify_center()
                    .items_center()
                    .whitespace_nowrap()
                    .font_family(mono_family)
                    .text_color(c.yellow_ink)
                    .text_size(rems(0.6875))
                    .child(
                        canvas(
                            |_, _, _| {},
                            move |bounds, (), window, _| {
                                cyber::paint_chamfer(
                                    bounds,
                                    cyber::ChamferStyle {
                                        cut_tr: 4.,
                                        cut_bl: 4.,
                                        fill: c.yellow,
                                        border: Some((1., c.yellow_ink.opacity(0.55))),
                                    },
                                    window,
                                );
                            },
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .child(div().relative().child(text))
            } else {
                div()
                    .absolute()
                    .left(relative(hover_pct))
                    .ml(rems(-1.25))
                    .top(rems(-1.5))
                    .w(rems(2.5))
                    .flex()
                    .justify_center()
                    .items_center()
                    .rounded(rems(0.25))
                    .bg(fg_color)
                    .text_color(bg_color)
                    .text_size(rems(0.6875))
                    .child(text)
            };
            element = element.child(tip);
        }

        element
    }
}
