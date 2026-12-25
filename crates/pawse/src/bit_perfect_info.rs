use std::rc::Rc;

use app_core::bit_perfect::{Explanation, explain};
use audio_output::BitPerfectStatus;
use gpui::prelude::FluentBuilder;
use gpui::{
    App, FontWeight, Hsla, IntoElement, ParentElement, SharedString, Styled, Window, div, px,
};
use gpui_component::{
    WindowExt,
    button::{Button, ButtonVariants},
    dialog::DialogFooter,
    v_flex,
};
use ui_resources::i18n::bit_perfect_strings;

use crate::audio_settings::NATIVE_RATE_WORDING;
use crate::services::Services;
use crate::theme_colors::Colors;

pub fn tooltip(status: &BitPerfectStatus) -> SharedString {
    app_core::bit_perfect::tooltip(status, NATIVE_RATE_WORDING)
}

pub fn open(window: &mut Window, cx: &mut App) {
    let status = cx.global::<Services>().output.bit_perfect_status();
    let explanation = Rc::new(explain(&status, NATIVE_RATE_WORDING));
    window.open_dialog(cx, move |dialog, _window, cx| {
        let s = bit_perfect_strings();
        dialog
            .w(px(520.))
            .close_button(false)
            .title(s.about_title.clone())
            .child(body(&explanation, Colors::muted_foreground(cx)))
            .footer(
                DialogFooter::new().child(
                    Button::new("bit-perfect-ok")
                        .label(s.got_it.clone())
                        .primary()
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                ),
            )
    });
}

fn body(explanation: &Explanation, muted: Hsla) -> impl IntoElement {
    v_flex()
        .gap_3()
        .children(
            explanation
                .intro
                .iter()
                .map(|text| div().child(text.clone())),
        )
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(explanation.status.clone()),
        )
        .children(explanation.issues.iter().map(|issue| {
            v_flex()
                .gap_1()
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .child(issue.label.clone()),
                )
                .children(
                    issue
                        .details
                        .iter()
                        .map(|text| div().text_color(muted).child(text.clone())),
                )
        }))
        .when_some(explanation.footnote.clone(), |el, footnote| {
            el.child(div().text_sm().text_color(muted).child(footnote))
        })
}
