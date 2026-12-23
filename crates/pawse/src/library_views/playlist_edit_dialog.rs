use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    App, AppContext, Context, Entity, FontWeight, Image, ImageFormat, IntoElement, ParentElement,
    Render, RenderImage, Styled, Subscription, Window, div, px,
};
use gpui_component::{
    Disableable, Sizable, WindowExt,
    button::{Button, ButtonVariants},
    dialog::{Cancel, Confirm, DialogFooter},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use ui_components::cover_thumb::{cover_mosaic, cover_tile};
use ui_resources::i18n::playlist_features_strings;

use crate::cover_art_cache::drop_atlas_tile;
use crate::library_views::playlist_appearance_dialog::open_playlist_appearance_dialog;
use crate::localization::tr;
use crate::playlist_appearance::describe_overrides;
use crate::services::Services;
use crate::theme_colors::Colors;

const EDIT_DIALOG_WIDTH: f32 = 460.;
const GROUP_DIALOG_WIDTH: f32 = 380.;
const PREVIEW_SIZE: f32 = 96.;

#[derive(Clone)]
enum CoverEdit {
    Keep,
    Clear,
    Replace { bytes: Vec<u8>, source_path: String },
}

struct PlaylistEditView {
    playlist_id: i64,
    playlist: music_library::PlaylistSummary,
    initial_name: String,
    file_backed: bool,
    name_input: Entity<InputState>,
    existing_custom_cover: Option<Arc<RenderImage>>,
    auto_covers: Vec<Arc<Image>>,
    cover_edit: CoverEdit,
    cover_preview: Option<Arc<RenderImage>>,
    picking: bool,
    _input_sub: Subscription,
}

impl PlaylistEditView {
    fn new(
        playlist: music_library::PlaylistSummary,
        auto_covers: Vec<Arc<Image>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_name = playlist.name.clone();
        let file_backed = playlist.file_path.is_some();
        let existing_custom_cover = playlist.cover_art_id.and_then(|id| {
            let services = cx.global::<Services>();
            let (cache, library) = (services.cover_art_cache.clone(), services.library.clone());
            cache.borrow_mut().get_large(Some(id), &library, cx)
        });
        let name_input = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder(tr().playlist_name.clone());
            input.set_value(initial_name.clone(), window, cx);
            input
        });
        if !file_backed {
            name_input.update(cx, |s, cx| s.focus(window, cx));
        }
        let input_sub = cx.subscribe_in(
            &name_input,
            window,
            |_this, _input, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    window.dispatch_action(Box::new(Confirm { secondary: false }), cx);
                }
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        );
        Self {
            playlist_id: playlist.id,
            playlist,
            initial_name,
            file_backed,
            name_input,
            existing_custom_cover,
            auto_covers,
            cover_edit: CoverEdit::Keep,
            cover_preview: None,
            picking: false,
            _input_sub: input_sub,
        }
    }

    fn has_custom_cover(&self) -> bool {
        match self.cover_edit {
            CoverEdit::Keep => self.existing_custom_cover.is_some(),
            CoverEdit::Clear => false,
            CoverEdit::Replace { .. } => true,
        }
    }

    fn can_save(&self, cx: &App) -> bool {
        !self.picking && (self.file_backed || !self.name_input.read(cx).value().trim().is_empty())
    }

    fn pick_cover(&mut self, cx: &mut Context<Self>) {
        if self.picking {
            return;
        }
        self.picking = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let picked = rfd::AsyncFileDialog::new()
                .add_filter(
                    "Image",
                    &["jpg", "jpeg", "png", "webp", "JPG", "JPEG", "PNG", "WEBP"],
                )
                .pick_file()
                .await;
            let Some(handle) = picked else {
                let _ = this.update(cx, |this, cx| {
                    this.picking = false;
                    cx.notify();
                });
                return;
            };
            let path = handle.path().to_path_buf();
            let source_path = path.to_string_lossy().into_owned();
            let bytes = cx
                .background_executor()
                .spawn(async move { std::fs::read(&path) })
                .await;
            let Ok(bytes) = bytes else {
                let strings = playlist_features_strings();
                diagnostics::notify_error(
                    strings.cover_failed_title.to_string(),
                    strings.cover_unreadable.to_string(),
                );
                let _ = this.update(cx, |this, cx| {
                    this.picking = false;
                    cx.notify();
                });
                return;
            };
            let format = crate::cover_mode_view::sniff_image_format(&bytes);
            if !matches!(
                format,
                Some(ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::Webp)
            ) {
                let strings = playlist_features_strings();
                diagnostics::notify_error(
                    strings.cover_failed_title.to_string(),
                    strings.cover_bad_format.to_string(),
                );
                let _ = this.update(cx, |this, cx| {
                    this.picking = false;
                    cx.notify();
                });
                return;
            }
            let decoded = decode_preview(&bytes, cx).await;
            let _ = this.update(cx, |this, cx| {
                this.picking = false;
                if let Some(preview) = decoded {
                    this.release_preview(cx);
                    this.cover_preview = Some(preview);
                    this.cover_edit = CoverEdit::Replace { bytes, source_path };
                } else {
                    let strings = playlist_features_strings();
                    diagnostics::notify_error(
                        strings.cover_failed_title.to_string(),
                        strings.cover_bad_format.to_string(),
                    );
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn clear_cover(&mut self, cx: &mut Context<Self>) {
        self.release_preview(cx);
        self.cover_edit = CoverEdit::Clear;
        cx.notify();
    }

    fn release_preview(&mut self, cx: &mut App) {
        if let Some(old) = self.cover_preview.take() {
            drop_atlas_tile(old, cx);
        }
    }

    fn save(&self, cx: &mut Context<Self>) -> bool {
        if self.picking {
            return false;
        }
        let new_name = self.name_input.read(cx).value().trim().to_string();
        if !self.file_backed && new_name.is_empty() {
            return false;
        }
        let library = cx.global::<Services>().library.clone();
        if !self.file_backed && new_name != self.initial_name {
            library.rename_playlist(self.playlist_id, &new_name);
        }
        match &self.cover_edit {
            CoverEdit::Keep => {}
            CoverEdit::Clear => {
                library.set_playlist_cover(self.playlist_id, None);
            }
            CoverEdit::Replace { bytes, source_path } => {
                let playlist_id = self.playlist_id;
                let bytes = bytes.clone();
                let source_path = source_path.clone();
                cx.background_executor()
                    .spawn(async move {
                        if let Some(cover_id) = library.save_cover_art(&bytes, &source_path, false)
                        {
                            library.set_playlist_cover(playlist_id, Some(cover_id));
                        } else {
                            let strings = playlist_features_strings();
                            diagnostics::notify_error(
                                strings.cover_failed_title.to_string(),
                                strings.cover_save_failed.to_string(),
                            );
                        }
                    })
                    .detach();
            }
        }
        true
    }
}

async fn decode_preview(bytes: &[u8], cx: &mut gpui::AsyncApp) -> Option<Arc<RenderImage>> {
    let format = crate::cover_mode_view::sniff_image_format(bytes)?;
    let owned = bytes.to_vec();
    let renderer = cx.update(|cx| cx.svg_renderer());
    cx.background_executor()
        .spawn(async move {
            Image::from_bytes(format, owned)
                .to_image_data(renderer)
                .ok()
        })
        .await
}

impl Render for PlaylistEditView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let strings = playlist_features_strings();
        let muted_fg = Colors::muted_foreground(cx);
        let placeholder_bg = Colors::secondary(cx);
        let preview = match (&self.cover_edit, &self.cover_preview) {
            (CoverEdit::Replace { .. }, Some(tile)) => {
                cover_tile(Some(tile), PREVIEW_SIZE, 8., placeholder_bg, muted_fg)
            }
            (CoverEdit::Keep, _) if self.existing_custom_cover.is_some() => cover_tile(
                self.existing_custom_cover.as_ref(),
                PREVIEW_SIZE,
                8.,
                placeholder_bg,
                muted_fg,
            ),
            _ => cover_mosaic(
                None,
                &self.auto_covers,
                PREVIEW_SIZE,
                2.,
                8.,
                4.,
                placeholder_bg,
                muted_fg,
            ),
        };

        v_flex()
            .gap_4()
            .child(
                v_flex()
                    .gap_1p5()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(strings.name_label.clone()),
                    )
                    .child(
                        Input::new(&self.name_input)
                            .small()
                            .disabled(self.file_backed),
                    )
                    .when(self.file_backed, |col| {
                        col.child(
                            div()
                                .text_xs()
                                .text_color(muted_fg)
                                .child(strings.file_playlist_name_note.clone()),
                        )
                    }),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(strings.cover_label.clone()),
                    )
                    .child(
                        h_flex().gap_4().items_center().child(preview).child(
                            v_flex()
                                .gap_2()
                                .child(
                                    Button::new("playlist-edit-pick-cover")
                                        .small()
                                        .label(strings.choose_image.clone())
                                        .loading(self.picking)
                                        .disabled(self.picking)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.pick_cover(cx);
                                        })),
                                )
                                .when(self.has_custom_cover(), |col| {
                                    col.child(
                                        Button::new("playlist-edit-clear-cover")
                                            .small()
                                            .ghost()
                                            .label(strings.use_auto_cover.clone())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.clear_cover(cx);
                                            })),
                                    )
                                }),
                        ),
                    ),
            )
            .child({
                let live_summary = cx
                    .global::<Services>()
                    .library
                    .playlists()
                    .into_iter()
                    .find(|p| p.id == self.playlist_id)
                    .unwrap_or_else(|| self.playlist.clone());
                let summary_text: gpui::SharedString = describe_overrides(
                    live_summary.theme_override.as_deref(),
                    live_summary.spectrum_override.as_deref(),
                )
                .map(Into::into)
                .unwrap_or_else(|| strings.appearance_app_default.clone());
                v_flex()
                    .gap_1p5()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(strings.appearance_section_label.clone()),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_xs()
                                    .text_color(muted_fg)
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(summary_text),
                            )
                            .child(
                                Button::new("playlist-edit-appearance")
                                    .small()
                                    .label(strings.theme_and_spectrum.clone())
                                    .on_click(move |_, window, cx| {
                                        open_playlist_appearance_dialog(
                                            live_summary.clone(),
                                            window,
                                            cx,
                                        );
                                    }),
                            ),
                    )
            })
    }
}

pub fn open_edit_playlist_dialog(
    playlist: music_library::PlaylistSummary,
    auto_covers: Vec<Arc<Image>>,
    window: &mut Window,
    cx: &mut App,
) {
    let view = cx.new(|cx| PlaylistEditView::new(playlist, auto_covers, window, cx));
    cx.observe_release(&view, |this, cx| this.release_preview(cx))
        .detach();
    let strings = playlist_features_strings();
    window.open_dialog(cx, move |dialog, _, cx| {
        let can_save = view.read(cx).can_save(cx);
        let saver = view.clone();
        dialog
            .w(px(EDIT_DIALOG_WIDTH))
            .close_button(false)
            .title(strings.edit_dialog_title.clone())
            .child(view.clone())
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("playlist-edit-cancel")
                            .label(tr().cancel.clone())
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(Cancel), cx)),
                    )
                    .child(
                        Button::new("playlist-edit-save")
                            .label(strings.save.clone())
                            .primary()
                            .disabled(!can_save)
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(Confirm { secondary: false }), cx)
                            }),
                    ),
            )
            .on_ok(move |_, _, cx| saver.update(cx, |this, cx| this.save(cx)))
    });
}

struct GroupNameView {
    input: Entity<InputState>,
    _sub: Subscription,
}

impl GroupNameView {
    fn new(initial: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let strings = playlist_features_strings();
        let input = cx.new(|cx| {
            let mut state =
                InputState::new(window, cx).placeholder(strings.group_name_placeholder.clone());
            if let Some(initial) = initial {
                state.set_value(initial, window, cx);
            }
            state
        });
        input.update(cx, |s, cx| s.focus(window, cx));
        let sub = cx.subscribe_in(
            &input,
            window,
            |_this, _input, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    window.dispatch_action(Box::new(Confirm { secondary: false }), cx);
                }
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        );
        Self { input, _sub: sub }
    }

    fn value(&self, cx: &App) -> String {
        self.input.read(cx).value().trim().to_string()
    }
}

impl Render for GroupNameView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().child(Input::new(&self.input).small())
    }
}

pub fn open_create_group_dialog(
    assign_playlist_id: Option<i64>,
    window: &mut Window,
    cx: &mut App,
) {
    let view = cx.new(|cx| GroupNameView::new(None, window, cx));
    let strings = playlist_features_strings();
    window.open_dialog(cx, move |dialog, _, cx| {
        let has_text = !view.read(cx).value(cx).is_empty();
        let reader = view.clone();
        dialog
            .w(px(GROUP_DIALOG_WIDTH))
            .close_button(false)
            .title(strings.new_group_title.clone())
            .child(view.clone())
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("group-create-cancel")
                            .label(tr().cancel.clone())
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(Cancel), cx)),
                    )
                    .child(
                        Button::new("group-create-ok")
                            .label(tr().create.clone())
                            .primary()
                            .disabled(!has_text)
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(Confirm { secondary: false }), cx)
                            }),
                    ),
            )
            .on_ok(move |_, _, cx| {
                let name = reader.read(cx).value(cx);
                if name.is_empty() {
                    return false;
                }
                let library = &cx.global::<Services>().library;
                if let Some(group) = library.create_playlist_group(&name)
                    && let Some(playlist_id) = assign_playlist_id
                {
                    library.set_playlist_group(playlist_id, Some(group.id));
                }
                true
            })
    });
}

pub fn open_rename_group_dialog(
    group: music_library::PlaylistGroup,
    window: &mut Window,
    cx: &mut App,
) {
    let group_id = group.id;
    let initial = group.name;
    let view = cx.new(|cx| GroupNameView::new(Some(initial), window, cx));
    let strings = playlist_features_strings();
    window.open_dialog(cx, move |dialog, _, cx| {
        let has_text = !view.read(cx).value(cx).is_empty();
        let reader = view.clone();
        dialog
            .w(px(GROUP_DIALOG_WIDTH))
            .close_button(false)
            .title(strings.rename_group_title.clone())
            .child(view.clone())
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("group-rename-cancel")
                            .label(tr().cancel.clone())
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(Cancel), cx)),
                    )
                    .child(
                        Button::new("group-rename-ok")
                            .label(tr().rename.clone())
                            .primary()
                            .disabled(!has_text)
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(Confirm { secondary: false }), cx)
                            }),
                    ),
            )
            .on_ok(move |_, _, cx| {
                let name = reader.read(cx).value(cx);
                if name.is_empty() {
                    return false;
                }
                cx.global::<Services>()
                    .library
                    .rename_playlist_group(group_id, &name);
                true
            })
    });
}

pub fn open_delete_group_dialog(group_id: i64, window: &mut Window, cx: &mut App) {
    let strings = playlist_features_strings();
    window.open_dialog(cx, move |dialog, _, cx| {
        dialog
            .w(px(GROUP_DIALOG_WIDTH))
            .overlay_closable(false)
            .close_button(false)
            .title(strings.delete_group_title.clone())
            .child(
                div()
                    .text_sm()
                    .text_color(Colors::muted_foreground(cx))
                    .child(strings.delete_group_message.clone()),
            )
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("group-delete-cancel")
                            .label(tr().cancel.clone())
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(Cancel), cx)),
                    )
                    .child(
                        Button::new("group-delete-ok")
                            .label(tr().delete.clone())
                            .danger()
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(Confirm { secondary: false }), cx)
                            }),
                    ),
            )
            .on_ok(move |_, _, cx| {
                cx.global::<Services>()
                    .library
                    .delete_playlist_group(group_id);
                true
            })
    });
}

pub fn open_delete_playlist_dialog(
    playlist_id: i64,
    playlist_name: String,
    window: &mut Window,
    cx: &mut App,
) {
    let strings = playlist_features_strings();
    let message: gpui::SharedString = strings.delete_playlist_message(&playlist_name).into();
    window.open_dialog(cx, move |dialog, _, cx| {
        dialog
            .w(px(GROUP_DIALOG_WIDTH))
            .overlay_closable(false)
            .close_button(false)
            .title(strings.delete_playlist_title.clone())
            .child(
                div()
                    .text_sm()
                    .text_color(Colors::muted_foreground(cx))
                    .child(message.clone()),
            )
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("playlist-delete-cancel")
                            .label(tr().cancel.clone())
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(Cancel), cx)),
                    )
                    .child(
                        Button::new("playlist-delete-ok")
                            .label(tr().delete.clone())
                            .danger()
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(Confirm { secondary: false }), cx)
                            }),
                    ),
            )
            .on_ok(move |_, _, cx| {
                cx.global::<Services>().library.delete_playlist(playlist_id);
                true
            })
    });
}
