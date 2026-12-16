//! The header of a playlist page (and All tracks): a mosaic of the playlist's
//! covers, the title, its stats, and in the room to the right a live mini
//! spectrum while something plays, or a calm shelf of its album covers.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, FontWeight, Hsla, Image, IntoElement, ParentElement, RenderImage,
    SharedString, Styled, div, px, rems,
};
use gpui_component::{h_flex, v_flex};
use ui_components::cover_thumb::{cover_mosaic, cover_thumb, cover_tile};

use crate::cover_art_cache::CoverArtCache;
use crate::library_service::LibraryService;
use crate::localization::tr;
use crate::spectrum_view::mini::{self, MiniSlot};

/// The list item's height (the hero plus its padding).
pub(crate) const HEIGHT: f32 = 148.;
const MOSAIC: f32 = 112.;
const MOSAIC_GAP: f32 = 2.;
const PANE_HEIGHT: f32 = 84.;
const SHELF_COVER: f32 = 44.;
const MAX_COVERS: usize = 12;
const TOP_ARTISTS: usize = 3;

/// What the hero shows about the playlist, built when its tracks load.
#[derive(Default)]
pub(crate) struct Hero {
    tracks: usize,
    total_ms: i64,
    top_artists: SharedString,
    custom_cover: Option<Arc<RenderImage>>,
    covers: Vec<Arc<Image>>,
}

impl Hero {
    pub(crate) fn load(
        tracks: &[Rc<music_library::Track>],
        artists: &HashMap<i64, SharedString>,
        custom_cover_id: Option<i64>,
        cover_cache: &mut CoverArtCache,
        library: &LibraryService,
        cx: &mut App,
    ) -> Self {
        let custom_cover =
            custom_cover_id.and_then(|id| cover_cache.get_large(Some(id), library, cx));
        let covers = distinct_ids(tracks.iter().map(|t| t.cover_art_id), MAX_COVERS)
            .into_iter()
            .filter_map(|id| cover_cache.get_small(Some(id), library))
            .collect();
        let names = tracks
            .iter()
            .filter_map(|t| artists.get(&t.id).map(|name| name.as_ref()));
        Self {
            tracks: tracks.len(),
            total_ms: total_ms(tracks.iter().map(|t| t.duration_ms)),
            top_artists: top_names(names, TOP_ARTISTS).join(" · ").into(),
            custom_cover,
            covers,
        }
    }

    pub(crate) fn set_custom_cover(
        &mut self,
        custom_cover_id: Option<i64>,
        cover_cache: &mut CoverArtCache,
        library: &LibraryService,
        cx: &mut App,
    ) {
        self.custom_cover =
            custom_cover_id.and_then(|id| cover_cache.get_large(Some(id), library, cx));
    }
}

/// The first `limit` distinct ids, in order of first appearance.
pub(crate) fn distinct_ids(ids: impl Iterator<Item = Option<i64>>, limit: usize) -> Vec<i64> {
    let mut out: Vec<i64> = Vec::with_capacity(limit);
    for id in ids.flatten() {
        if out.len() == limit {
            break;
        }
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

pub(crate) fn total_ms(durations: impl Iterator<Item = Option<i64>>) -> i64 {
    durations.flatten().filter(|ms| *ms > 0).sum()
}

/// The `limit` most frequent non-empty names, most tracks first; a tie keeps
/// the order the names first appear in.
pub(crate) fn top_names<'a>(names: impl Iterator<Item = &'a str>, limit: usize) -> Vec<&'a str> {
    // name → (tracks, first appearance); All tracks can be a whole library
    let mut counts: HashMap<&str, (usize, usize)> = HashMap::new();
    for (ix, name) in names.filter(|n| !n.is_empty()).enumerate() {
        counts.entry(name).or_insert((0, ix)).0 += 1;
    }
    let mut ranked: Vec<(&str, (usize, usize))> = counts.into_iter().collect();
    ranked.sort_unstable_by_key(|(_, (count, first))| (std::cmp::Reverse(*count), *first));
    ranked.into_iter().take(limit).map(|(n, _)| n).collect()
}

/// `1:02:03` from an hour up, else `4:05`: digits read the same in every
/// language.
pub(crate) fn fmt_total(ms: i64) -> String {
    let secs = ms.max(0) / 1_000;
    let (h, m, s) = (secs / 3_600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[derive(Clone, Copy)]
pub(crate) struct HeroColors {
    pub foreground: Hsla,
    pub muted_fg: Hsla,
    pub placeholder_bg: Hsla,
    pub placeholder_fg: Hsla,
}

fn mosaic(
    custom: Option<&Arc<RenderImage>>,
    covers: &[Arc<Image>],
    colors: HeroColors,
) -> AnyElement {
    if let Some(custom) = custom {
        return div()
            .flex_shrink_0()
            .child(cover_tile(
                Some(custom),
                MOSAIC,
                8.,
                colors.placeholder_bg,
                colors.placeholder_fg,
            ))
            .into_any_element();
    }
    cover_mosaic(
        None,
        covers,
        MOSAIC,
        MOSAIC_GAP,
        8.,
        5.,
        colors.placeholder_bg,
        colors.placeholder_fg,
    )
}

/// A right-aligned row of the playlist's covers, fading out to the left:
/// what the room beside the title shows while nothing plays. A narrow header
/// clips it from the left.
fn shelf(covers: &[Arc<Image>], colors: HeroColors) -> AnyElement {
    let count = covers.len();
    if count < 2 {
        return div().into_any_element();
    }
    h_flex()
        .size_full()
        .justify_end()
        .items_end()
        .gap_2()
        .children(covers.iter().enumerate().map(|(i, cover)| {
            // the rightmost is the most opaque
            let from_right = (count - 1 - i) as f32;
            div()
                .flex_shrink_0()
                .opacity((0.85 - from_right * 0.08).max(0.18))
                .child(cover_thumb(
                    Some(cover),
                    SHELF_COVER,
                    4.,
                    colors.placeholder_bg,
                    colors.placeholder_fg,
                ))
        }))
        .into_any_element()
}

pub(crate) fn render(
    name: SharedString,
    unavailable: Option<SharedString>,
    appearance_action: Option<AnyElement>,
    hero: &Hero,
    mini: Option<MiniSlot>,
    colors: HeroColors,
) -> AnyElement {
    let mut stats = tr().n_tracks(hero.tracks as i64);
    if hero.total_ms > 0 {
        stats.push_str(" · ");
        stats.push_str(&fmt_total(hero.total_ms));
    }
    let text = v_flex()
        .flex_shrink(1.)
        .min_w(rems(10.))
        .max_w(rems(30.))
        .gap_1()
        .child(
            div()
                .text_2xl()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colors.foreground)
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(name),
        )
        .child(
            h_flex()
                .gap_3()
                .text_sm()
                .text_color(colors.muted_fg)
                .child(div().whitespace_nowrap().child(stats))
                .children(unavailable.map(|label| div().whitespace_nowrap().child(label))),
        )
        .when(!hero.top_artists.is_empty(), |d| {
            d.child(
                div()
                    .text_xs()
                    .text_color(colors.muted_fg)
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(hero.top_artists.clone()),
            )
        })
        .children(appearance_action);
    let pane = div()
        .flex_1()
        .min_w(px(0.))
        .h(px(PANE_HEIGHT))
        .overflow_hidden()
        .child(match mini {
            Some(slot) => mini::placeholder(slot).into_any_element(),
            None => shelf(&hero.covers, colors),
        });
    h_flex()
        .w_full()
        .h(px(HEIGHT))
        .px_4()
        .pb_3()
        .gap_5()
        .items_end()
        .child(mosaic(hero.custom_cover.as_ref(), &hero.covers, colors))
        .child(text)
        .child(pane)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinct_ids_keep_first_appearance_and_skip_missing() {
        let ids = [Some(3), None, Some(1), Some(3), Some(2), Some(1), Some(9)];
        assert_eq!(distinct_ids(ids.into_iter(), 3), vec![3, 1, 2]);
        assert_eq!(distinct_ids(ids.into_iter(), 10), vec![3, 1, 2, 9]);
        assert!(distinct_ids([None, None].into_iter(), 4).is_empty());
    }

    #[test]
    fn total_ignores_unknown_and_negative_durations() {
        let durations = [Some(60_000), None, Some(-5), Some(1_500)];
        assert_eq!(total_ms(durations.into_iter()), 61_500);
    }

    #[test]
    fn top_names_rank_by_count_then_first_appearance() {
        let names = ["B", "A", "", "A", "C", "B", "D"];
        assert_eq!(top_names(names.into_iter(), 3), vec!["B", "A", "C"]);
        assert_eq!(top_names(["X"].into_iter(), 3), vec!["X"]);
        assert!(top_names([""].into_iter(), 3).is_empty());
    }

    #[test]
    fn totals_read_as_clock_time() {
        assert_eq!(fmt_total(0), "0:00");
        assert_eq!(fmt_total(65_000), "1:05");
        assert_eq!(fmt_total(59 * 60_000 + 59_999), "59:59");
        assert_eq!(fmt_total(3_600_000), "1:00:00");
        assert_eq!(fmt_total(2 * 3_600_000 + 13 * 60_000 + 5_000), "2:13:05");
    }
}
