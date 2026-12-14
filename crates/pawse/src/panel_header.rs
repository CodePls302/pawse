use std::time::Duration;

use gpui::prelude::FluentBuilder;
use gpui::{
    Animation, AnimationExt, App, Div, ElementId, FontWeight, Hsla, InteractiveElement,
    IntoElement, ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled,
    Transformation, div, percentage, px, rems, svg,
};
use gpui_component::{ActiveTheme, h_flex, tooltip::Tooltip};
use ui_components::cyber;

use crate::theme_colors::Colors;

pub(crate) const HEADER_HEIGHT: f32 = 40.;
pub(crate) const BUTTON_SIZE: f32 = 28.;
pub(crate) const ICON_SIZE: f32 = 16.;

pub fn panel_header(title: SharedString, actions: Div, cx: &App) -> Div {
    let cyber_chrome = cyber::chrome(cx);
    let mono_family = cx.theme().mono_font_family.clone();
    let title_el = if let Some(c) = cyber_chrome {
        h_flex()
            .items_center()
            .gap_1p5()
            .child(
                div()
                    .text_xs()
                    .font_family(mono_family)
                    .font_weight(FontWeight::BOLD)
                    .text_color(c.signal)
                    .child("//"),
            )
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(Colors::foreground(cx))
                    .child(title.to_uppercase()),
            )
            .into_any_element()
    } else {
        div()
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(Colors::foreground(cx))
            .child(title)
            .into_any_element()
    };

    h_flex()
        .w_full()
        .h(px(HEADER_HEIGHT))
        .flex_shrink_0()
        .px_4()
        .items_center()
        .justify_between()
        .when_some(cyber_chrome, |d, c| {
            d.border_b(px(1.)).border_color(c.border)
        })
        .child(title_el)
        .child(actions)
}

pub fn panel_header_actions() -> Div {
    h_flex().items_center().gap_1()
}

pub fn panel_header_button(
    id: &'static str,
    icon: &'static str,
    tooltip: SharedString,
    cx: &App,
) -> Stateful<Div> {
    panel_header_button_colored(id, icon, tooltip, Colors::muted_foreground(cx), cx)
}

pub fn panel_header_button_colored(
    id: &'static str,
    icon: &'static str,
    tooltip: SharedString,
    color: Hsla,
    cx: &App,
) -> Stateful<Div> {
    let hover_bg = Colors::muted(cx);
    let is_cyber = cyber::is_active(cx);
    div()
        .id(id)
        .flex_shrink_0()
        .size(rems(BUTTON_SIZE / 16.))
        .flex()
        .items_center()
        .justify_center()
        .when(!is_cyber, |d| d.rounded_full())
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .child(
            svg()
                .path(icon)
                .size(rems(ICON_SIZE / 16.))
                .text_color(color),
        )
}

pub fn panel_header_segments(cx: &App) -> Div {
    let is_cyber = cyber::is_active(cx);
    h_flex()
        .flex_shrink_0()
        .items_center()
        .mr_1()
        .when(!is_cyber, |d| d.rounded_full())
        .border_1()
        .border_color(Colors::border(cx))
}

pub fn panel_header_segment(
    id: impl Into<ElementId>,
    icon: &'static str,
    tooltip: SharedString,
    selected: bool,
    spinning: bool,
    cx: &App,
) -> Stateful<Div> {
    let hover_bg = Colors::muted(cx);
    let is_cyber = cyber::is_active(cx);
    let icon_color = if selected {
        Colors::foreground(cx)
    } else {
        Colors::muted_foreground(cx)
    };
    let icon = svg()
        .path(icon)
        .size(rems(ICON_SIZE / 16.))
        .text_color(icon_color);
    let id = id.into();
    div()
        .id(id.clone())
        .flex_shrink_0()
        .size(rems(BUTTON_SIZE / 16.))
        .flex()
        .items_center()
        .justify_center()
        .when(!is_cyber, |d| d.rounded_full())
        .cursor_pointer()
        .when(selected, |d| d.bg(hover_bg))
        .hover(move |s| s.bg(hover_bg))
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .map(|d| {
            if spinning {
                d.child(icon.with_animation(
                    id,
                    Animation::new(Duration::from_secs(1)).repeat(),
                    |icon, delta| {
                        icon.with_transformation(Transformation::rotate(percentage(delta)))
                    },
                ))
            } else {
                d.child(icon)
            }
        })
}
