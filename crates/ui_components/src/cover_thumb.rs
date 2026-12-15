use std::sync::Arc;

use gpui::{
    AnyElement, Hsla, Image, IntoElement, ObjectFit, ParentElement, RenderImage, Styled,
    StyledImage, div, img, px,
};
use gpui_component::{h_flex, v_flex};

use crate::cover_placeholder::{artist_placeholder, cover_placeholder};

pub fn cover_thumb(
    cover: Option<&Arc<Image>>,
    size: f32,
    radius: f32,
    bg: Hsla,
    fg: Hsla,
) -> AnyElement {
    match cover {
        Some(c) => img(c.clone())
            .w(px(size))
            .h(px(size))
            .rounded(px(radius))
            .object_fit(ObjectFit::Cover)
            .with_fallback(move || cover_placeholder(size, radius, bg, fg).into_any_element())
            .into_any_element(),
        None => cover_placeholder(size, radius, bg, fg).into_any_element(),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn cover_mosaic(
    custom: Option<&Arc<Image>>,
    covers: &[Arc<Image>],
    size: f32,
    gap: f32,
    radius: f32,
    cell_radius: f32,
    bg: Hsla,
    fg: Hsla,
) -> AnyElement {
    if let Some(custom) = custom {
        return div()
            .flex_shrink_0()
            .child(cover_thumb(Some(custom), size, radius, bg, fg))
            .into_any_element();
    }
    if covers.len() < 4 {
        return div()
            .flex_shrink_0()
            .child(cover_thumb(covers.first(), size, radius, bg, fg))
            .into_any_element();
    }
    let cell = (size - gap) / 2.;
    let row = |pair: &[Arc<Image>]| {
        h_flex().gap(px(gap)).children(
            pair.iter()
                .map(|c| cover_thumb(Some(c), cell, cell_radius, bg, fg)),
        )
    };
    v_flex()
        .flex_shrink_0()
        .gap(px(gap))
        .child(row(&covers[..2]))
        .child(row(&covers[2..4]))
        .into_any_element()
}

pub fn cover_tile(
    cover: Option<&Arc<RenderImage>>,
    size: f32,
    radius: f32,
    bg: Hsla,
    fg: Hsla,
) -> AnyElement {
    match cover {
        Some(c) => img(c.clone())
            .w(px(size))
            .h(px(size))
            .rounded(px(radius))
            .object_fit(ObjectFit::Cover)
            .into_any_element(),
        None => cover_placeholder(size, radius, bg, fg).into_any_element(),
    }
}

pub fn artist_tile(
    photo: Option<&Arc<RenderImage>>,
    size: f32,
    radius: f32,
    bg: Hsla,
    fg: Hsla,
) -> AnyElement {
    match photo {
        Some(p) => img(p.clone())
            .flex_shrink_0()
            .w(px(size))
            .h(px(size))
            .rounded(px(radius))
            .object_fit(ObjectFit::Cover)
            .into_any_element(),
        None => artist_placeholder(size, radius, bg, fg).into_any_element(),
    }
}
