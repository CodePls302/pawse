use gpui::{App, Hsla, Styled, px};
use gpui_component::ActiveTheme;
use ui_components::cyber;

use crate::theme_colors::Colors;

/// Styling for the currently-playing row, shared by every track list and the
/// queue. Fills the row with `list_active` and adds a left accent border;
/// the bottom divider is dropped so only the left accent shows.
///
/// Rows use `pl_4` (`1rem`, which equals `cx.theme().font_size`) and a 1px
/// bottom border. The added left border and dropped bottom border would
/// otherwise inset the content and shift it, so left padding is trimmed to
/// `font_size - border_w` (keeping stock themes at `px(15.)` on the default
/// scale) and 1px is added back to the bottom — content stays aligned across
/// all font scales.
pub fn current_row<E: Styled>(el: E, cx: &App) -> E {
    if cyber::is_active(cx) {
        let pad_l = (cx.theme().font_size - px(3.)).max(px(0.));
        el.bg(Colors::list_active(cx))
            .border_b(px(0.))
            .pb(px(1.))
            .border_l(px(3.))
            .pl(pad_l)
            .border_color(Colors::list_active_border(cx))
    } else {
        el.bg(Colors::list_active(cx))
            .border_b(px(0.))
            .pb(px(1.))
            .border_l(px(1.))
            .pl(px(15.))
            .border_color(Colors::list_active_border(cx))
    }
}

/// Optional title highlight color for the currently-playing track row.
/// Returns `Some(yellow)` in Night City Dark ("active quest" highlight) and
/// `Some(primary)` in Trauma Team Light; `None` for all other themes.
pub fn current_title_color(cx: &App) -> Option<Hsla> {
    cyber::chrome(cx).map(|c| c.active_title)
}

/// Subtle highlight style for a keyboard-focused track row when navigating a
/// track list (does not shift text alignment).
pub fn highlighted_row<E: Styled>(el: E, is_current: bool, cx: &App) -> E {
    if is_current {
        el.bg(Colors::list_hover(cx))
    } else {
        el.bg(Colors::list_hover(cx))
            .border_l(px(2.))
            .pl((cx.theme().font_size - px(2.)).max(px(0.)))
            .border_color(Colors::primary(cx).opacity(0.75))
    }
}
