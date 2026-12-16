use gpui::{
    Anchor, AnyElement, App, Hsla, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::{
    Sizable, ThemeRegistry,
    button::Button,
    h_flex,
    menu::{DropdownMenu, PopupMenu, PopupMenuItem},
};
use ui_resources::i18n::Lang;

use crate::localization::tr;
use crate::settings_store::{
    LangChoice, SettingsStore, ThemeChoice, apply_theme, notify_save_error,
};
use crate::theme_colors::Colors;

const MENU_MAX_HEIGHT: f32 = 360.;

pub fn theme_label(choice: &ThemeChoice) -> SharedString {
    match choice {
        ThemeChoice::System => tr().system.clone(),
        ThemeChoice::Named(name) => SharedString::from(name.clone()),
    }
}

pub fn theme_options(cx: &App) -> Vec<ThemeChoice> {
    let mut themes = ThemeRegistry::global(cx).sorted_themes();
    themes.sort_by(|a, b| {
        b.mode
            .is_dark()
            .cmp(&a.mode.is_dark())
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    std::iter::once(ThemeChoice::System)
        .chain(
            themes
                .into_iter()
                .map(|theme| ThemeChoice::Named(theme.name.to_string())),
        )
        .collect()
}

fn parse_hex_color(raw: &str) -> Option<Hsla> {
    let hex = raw.trim().strip_prefix('#')?;
    let rgb = match hex.len() {
        6 => u32::from_str_radix(hex, 16).ok()?,
        8 => u32::from_str_radix(&hex[..6], 16).ok()?,
        _ => return None,
    };
    Some(gpui::rgb(rgb).into())
}

pub fn theme_swatch_colors(choice: &ThemeChoice, cx: &App) -> Option<(Hsla, Hsla, Hsla)> {
    let ThemeChoice::Named(name) = choice else {
        return None;
    };
    let config = ThemeRegistry::global(cx).themes().get(name.as_str())?;
    let bg = config
        .colors
        .background
        .as_deref()
        .and_then(parse_hex_color)?;
    let primary = config
        .colors
        .primary
        .as_deref()
        .and_then(parse_hex_color)
        .unwrap_or(bg);
    let fg = config
        .colors
        .foreground
        .as_deref()
        .and_then(parse_hex_color)
        .unwrap_or(primary);
    Some((bg, primary, fg))
}

pub fn theme_swatch_dots(choice: &ThemeChoice, border: Hsla, cx: &App) -> Option<AnyElement> {
    let (bg, primary, fg) = theme_swatch_colors(choice, cx)?;
    let dot = |color: Hsla| {
        div()
            .size(px(9.))
            .rounded_full()
            .bg(color)
            .border_1()
            .border_color(border.opacity(0.65))
    };
    Some(
        h_flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(2.))
            .child(dot(bg))
            .child(dot(primary))
            .child(dot(fg))
            .into_any_element(),
    )
}

fn choose_theme(choice: &ThemeChoice, cx: &mut App) {
    if let Err(e) = cx.global_mut::<SettingsStore>().set_theme(choice.clone()) {
        notify_save_error(cx, e);
    }
    crate::playlist_appearance::apply_effective_theme(cx);
}

fn restore_saved_theme(cx: &mut App) {
    crate::playlist_appearance::apply_effective_theme(cx);
}

fn theme_menu(menu: PopupMenu, cx: &App) -> PopupMenu {
    let current = cx.global::<SettingsStore>().theme();
    let border = Colors::border(cx);
    theme_options(cx).into_iter().enumerate().fold(
        menu.max_h(px(MENU_MAX_HEIGHT)).scrollable(true),
        |menu, (ix, choice)| {
            let checked = choice == current;
            let label = theme_label(&choice);
            let swatches = theme_swatch_colors(&choice, cx);
            let preview = choice.clone();
            menu.item(
                PopupMenuItem::element(move |_, _| {
                    let preview = preview.clone();
                    let dots = swatches.map(|(bg, primary, fg)| {
                        let dot = |color: Hsla| {
                            div()
                                .size(px(9.))
                                .rounded_full()
                                .bg(color)
                                .border_1()
                                .border_color(border.opacity(0.65))
                        };
                        h_flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(2.))
                            .child(dot(bg))
                            .child(dot(primary))
                            .child(dot(fg))
                    });
                    h_flex()
                        .id(("theme-option", ix))
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(label.clone())
                        .children(dots)
                        .on_hover(move |hovered, _, cx| {
                            if *hovered {
                                apply_theme(&preview, cx);
                            }
                        })
                })
                .checked(checked)
                .on_click(move |_, _, cx| choose_theme(&choice, cx)),
            )
        },
    )
}

pub fn theme_dropdown(id: &'static str, anchor: Anchor, cx: &App) -> AnyElement {
    let label = theme_label(&cx.global::<SettingsStore>().theme());
    Button::new(id)
        .small()
        .label(label)
        .dropdown_caret(true)
        .dropdown_menu_with_anchor(anchor, |menu, _, cx| theme_menu(menu, cx))
        .on_open_change(|open, _, cx| {
            if !*open {
                restore_saved_theme(cx);
            }
        })
        .into_any_element()
}

fn lang_label(choice: &LangChoice) -> SharedString {
    match choice {
        LangChoice::System => tr().system.clone(),
        LangChoice::Named(code) => Lang::all()
            .iter()
            .find(|lang| lang.code() == code)
            .map_or_else(|| tr().unknown.clone(), |lang| lang.display_name().into()),
    }
}

fn choose_lang(choice: LangChoice, cx: &mut App) {
    if let Err(e) = cx.global_mut::<SettingsStore>().set_language(choice) {
        notify_save_error(cx, e);
    }
    crate::localization::notify_lang_changed(cx);
    crate::app_menu::set_menus(cx);
    cx.refresh_windows();
}

fn lang_menu(menu: PopupMenu, cx: &App) -> PopupMenu {
    let current = cx.global::<SettingsStore>().language();
    let options = std::iter::once(LangChoice::System).chain(
        Lang::all()
            .iter()
            .map(|lang| LangChoice::Named(lang.code().to_string())),
    );
    options.fold(
        menu.max_h(px(MENU_MAX_HEIGHT)).scrollable(true),
        |menu, choice| {
            let checked = choice == current;
            menu.item(
                PopupMenuItem::new(lang_label(&choice))
                    .checked(checked)
                    .on_click(move |_, _, cx| choose_lang(choice.clone(), cx)),
            )
        },
    )
}

pub fn language_dropdown(id: &'static str, anchor: Anchor, cx: &App) -> AnyElement {
    let label = lang_label(&cx.global::<SettingsStore>().language());
    Button::new(id)
        .small()
        .label(label)
        .dropdown_caret(true)
        .dropdown_menu_with_anchor(anchor, |menu, _, cx| lang_menu(menu, cx))
        .into_any_element()
}
