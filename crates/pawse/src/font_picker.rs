//! Typeface picker: one chip per font, each label drawn in the font it names.
//! Used by the Cover view quick menu and the Appearance settings.

use gpui::{
    App, Hsla, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::h_flex;
use ui_components::cyber;

use crate::settings_store::{AppFont, SettingsStore, apply_app_font, notify_save_error};
use crate::theme_colors::Colors;

#[derive(Clone, Copy)]
pub struct ChipStyle {
    pub idle_bg: Hsla,
    pub hover_bg: Hsla,
    pub idle_fg: Hsla,
    pub selected_bg: Hsla,
    pub selected_fg: Hsla,
}

pub fn choose(font: AppFont, cx: &mut App) {
    if let Err(e) = cx.global_mut::<SettingsStore>().set_app_font(font) {
        notify_save_error(cx, e);
    }
    apply_app_font(font, cx);
}

pub fn picker(id: &'static str, style: ChipStyle, text_size: f32, cx: &App) -> gpui::Div {
    let current = cx.global::<SettingsStore>().app_font();
    let is_cyber = cyber::is_active(cx);
    let cyber_border = Colors::border(cx);
    let mut row = h_flex().flex_wrap().gap_1();
    for (i, font) in AppFont::ALL.into_iter().enumerate() {
        let selected = font == current;
        let mut label = div().text_size(px(text_size)).child(font.label());
        if let Some(family) = font.family() {
            label = label.font_family(family);
        }
        let chip = div()
            .id((id, i))
            .px_2()
            .py(px(3.))
            .rounded(px(if is_cyber { 0. } else { 7. }))
            .when(is_cyber, |d| {
                d.border_1().border_color(if selected {
                    style.selected_bg
                } else {
                    cyber_border
                })
            })
            .cursor_pointer()
            .bg(if selected {
                style.selected_bg
            } else {
                style.idle_bg
            })
            .text_color(if selected {
                style.selected_fg
            } else {
                style.idle_fg
            })
            .when(!selected, |d| d.hover(move |s| s.bg(style.hover_bg)))
            .on_click(move |_, _, cx| choose(font, cx))
            .child(label);
        row = row.child(chip);
    }
    row
}

use gpui::prelude::FluentBuilder as _;
