use gpui::{
    ClickEvent, Context, InteractiveElement, IntoElement, ParentElement, Render,
    StatefulInteractiveElement, Styled, Subscription, Window, div, prelude::FluentBuilder, px, svg,
};
use gpui_component::tooltip::Tooltip;
use ui_components::cyber;

use crate::library_service::LibraryEvent;
use crate::localization::tr;
use crate::playback_queue::RepeatMode;
use crate::services::Services;
use crate::theme_colors::Colors;

pub struct RepeatButton {
    _subscription: Subscription,
}

impl RepeatButton {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let bus = cx.global::<Services>().library_event_bus.clone();
        let subscription = cx.subscribe(&bus, |_, _, event: &LibraryEvent, cx| {
            if matches!(event, LibraryEvent::PlaybackModeChanged) {
                cx.notify();
            }
        });
        Self {
            _subscription: subscription,
        }
    }

    fn on_click(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        crate::services::cycle_repeat(cx);
        cx.notify();
    }
}

impl Render for RepeatButton {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mode = cx.global::<Services>().playback_queue.borrow().repeat();
        let strings = tr();
        let (icon, color, tooltip_text) = match mode {
            RepeatMode::Off => (
                "icons/repeat.svg",
                Colors::muted_foreground(cx),
                &strings.repeat_off,
            ),
            RepeatMode::All => ("icons/repeat.svg", Colors::primary(cx), &strings.repeat_all),
            RepeatMode::One => (
                "icons/repeat-one.svg",
                Colors::primary(cx),
                &strings.repeat_one,
            ),
            RepeatMode::StopAfterTrack => (
                "icons/stop-after-track.svg",
                Colors::primary(cx),
                &strings.stop_after_track,
            ),
        };
        let tooltip_text = tooltip_text.clone();
        let is_cyber = cyber::is_active(cx);
        let muted = Colors::muted(cx);
        let border = Colors::border(cx);
        let active = mode != RepeatMode::Off;

        div()
            .id("repeat_button")
            .cursor_pointer()
            .size(px(36.))
            .flex()
            .items_center()
            .justify_center()
            .when(!is_cyber, |d| d.rounded_full())
            .when(is_cyber, |d| {
                d.border_1().border_color(if active {
                    Colors::primary(cx)
                } else {
                    gpui::transparent_black()
                })
            })
            .hover(move |style| {
                let s = style.bg(muted);
                if is_cyber { s.border_color(border) } else { s }
            })
            .tooltip(move |window, cx| Tooltip::new(tooltip_text.clone()).build(window, cx))
            .on_click(cx.listener(RepeatButton::on_click))
            .child(svg().path(icon).size(px(18.)).text_color(color))
    }
}
