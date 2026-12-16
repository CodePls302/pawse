//! A small, crisp copy of the spectrum for page headers (the playlist hero):
//! the same feed as Cover view and the backdrop, painted with the user's style
//! and colour by `paint`, in a style that reads at a header's height.
//!
//! To keep `LibraryView`'s `view_cache` intact at 30 fps, the hero only mounts
//! a zero-notify [`placeholder`] canvas that records its screen bounds and clip
//! mask into a shared [`MiniSlot`]. [`MiniSpectrumOverlay`] sits outside
//! `LibraryView` in `MainView`, observes the spectrum feed and paints into that
//! slot without ever invalidating the cached track list.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    App, Bounds, ContentMask, Context, Entity, EntityId, IntoElement, ParentElement, Pixels,
    Render, Styled, Subscription, Window, canvas, div,
};

use super::playlist_waveform::WAVEFORM_MIN_WIDTH;
use super::{SpectrumView, effective_style, shared};
use crate::settings_store::SpectrumStyle;

/// Narrower than this the mini spectrum paints nothing (a squeezed header).
pub const MIN_WIDTH: f32 = 120.;

/// What a [`MiniSlot`] renders when active.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotKind {
    HeroSpectrum,
    PlaylistWaveform,
}

/// The style the mini spectrum draws for the user's `style`: the ones with
/// label rows, scales or a cover to sit on become the plain silhouette, the
/// disc (which wants a square) becomes Monstercat bars; the rest are kept.
pub fn mini_style(style: SpectrumStyle) -> SpectrumStyle {
    match style {
        SpectrumStyle::Cover
        | SpectrumStyle::Silhouette
        | SpectrumStyle::Zones
        | SpectrumStyle::Analyzer => SpectrumStyle::Silhouette,
        SpectrumStyle::Gutter => SpectrumStyle::Monstercat,
        SpectrumStyle::Monstercat
        | SpectrumStyle::SoundCloud
        | SpectrumStyle::Braindance
        | SpectrumStyle::Wavetrain3D
        | SpectrumStyle::WavetrainRibbon3D
        | SpectrumStyle::WavetrainMesh3D => style,
    }
}

/// Whether a mini spectrum has something to show: a feed exists (a main
/// window), the output has a tap (not casting to a renderer) and motion is
/// not reduced. The host adds its own "playing" condition.
pub fn available(cx: &App) -> bool {
    shared(cx).is_some()
        && !cx.reduce_motion()
        && cx
            .global::<crate::services::Services>()
            .player
            .has_signal_tap()
}

/// Screen bounds and clip mask of the currently visible playlist hero or row slot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlotTarget {
    pub bounds: Bounds<Pixels>,
    pub mask: ContentMask<Pixels>,
    pub kind: SlotKind,
}

/// Shared hand-off between `LibraryView` (cached) and [`MiniSpectrumOverlay`]
/// (uncached sibling). Mutated only during `LibraryView`'s real prepaint: when
/// `LibraryView` is replayed from cache, the previous target stays valid.
#[derive(Clone, Default)]
pub struct MiniSlot(Rc<RefCell<Option<SlotTarget>>>);

impl MiniSlot {
    pub fn clear(&self) {
        *self.0.borrow_mut() = None;
    }

    pub fn record(&self, bounds: Bounds<Pixels>, mask: ContentMask<Pixels>) {
        self.record_kind(bounds, mask, SlotKind::HeroSpectrum);
    }

    pub fn record_kind(&self, bounds: Bounds<Pixels>, mask: ContentMask<Pixels>, kind: SlotKind) {
        *self.0.borrow_mut() = Some(SlotTarget { bounds, mask, kind });
    }

    pub fn get(&self) -> Option<SlotTarget> {
        *self.0.borrow()
    }
}

/// Placed as the first child of `LibraryView`: clears the slot whenever
/// `LibraryView` genuinely repaints, so navigating away or scrolling the hero
/// off screen drops the slot in the same frame. Skipped when `LibraryView` is
/// replayed from cache.
pub fn clear_on_prepaint(slot: MiniSlot) -> impl IntoElement {
    canvas(
        move |_, _, _| {
            slot.clear();
        },
        |_, (), _, _| {},
    )
    .absolute()
    .size_0()
}

/// Placed inside the playlist hero's right-hand pane while a track is playing:
/// records the pane's exact window bounds and scroll clip mask without
/// notifying or subscribing to the spectrum feed.
pub fn placeholder(slot: MiniSlot) -> impl IntoElement {
    canvas(
        move |bounds, window, _| {
            slot.record(bounds, window.content_mask());
        },
        |_, (), _, _| {},
    )
    .size_full()
}

/// Placed inside the currently playing playlist row between the playlist name
/// and track count: records the waveform's bounds and scroll clip mask for
/// [`MiniSpectrumOverlay`] to paint smoothly without invalidating `LibraryView`.
pub fn waveform_placeholder(slot: MiniSlot) -> impl IntoElement {
    canvas(
        move |bounds, window, _| {
            slot.record_kind(bounds, window.content_mask(), SlotKind::PlaylistWaveform);
        },
        |_, (), _, _| {},
    )
    .size_full()
}

/// Whether the recorded slot should keep the feed consumer active.
pub(crate) fn active_width(host_visible: bool, target: Option<SlotTarget>) -> Option<f32> {
    if !host_visible {
        return None;
    }
    let target = target?;
    let width = f32::from(target.bounds.size.width);
    let min_width = match target.kind {
        SlotKind::HeroSpectrum => MIN_WIDTH,
        SlotKind::PlaylistWaveform => WAVEFORM_MIN_WIDTH,
    };
    (width >= min_width).then_some(width)
}

/// Sibling overlay owned by `MainView` (outside `LibraryView`'s cache).
/// Paints the live mini spectrum into the latest [`MiniSlot`] target.
pub struct MiniSpectrumOverlay {
    id: EntityId,
    feed: Entity<SpectrumView>,
    slot: MiniSlot,
    host_visible: bool,
    registered: bool,
    width: f32,
    _observe: Subscription,
    _release: Subscription,
}

impl MiniSpectrumOverlay {
    pub fn new(feed: Entity<SpectrumView>, slot: MiniSlot, cx: &mut Context<Self>) -> Self {
        let id = cx.entity_id();
        let observe = cx.observe(&feed, |this: &mut Self, _, cx| this.on_feed_frame(cx));
        let release = cx.on_release(move |this: &mut Self, cx: &mut App| {
            if this.registered {
                this.feed
                    .update(cx, |feed, cx| feed.set_consumer(id, None, cx));
            }
        });
        Self {
            id,
            feed,
            slot,
            host_visible: true,
            registered: false,
            width: 0.,
            _observe: observe,
            _release: release,
        }
    }

    /// `MainView` updates this every render (`!cover_mode && !show_settings &&
    /// !show_tools`). Leaving the library releases the feed at once.
    pub fn set_host_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.host_visible == visible {
            return;
        }
        self.host_visible = visible;
        if !visible {
            self.sync_consumer(None, cx);
        }
    }

    fn on_feed_frame(&mut self, cx: &mut Context<Self>) {
        if active_width(self.host_visible, self.slot.get()).is_some() && self.registered {
            self.feed.update(cx, |feed, _| feed.note_paint_requested());
            cx.notify();
        }
    }

    fn sync_consumer(&mut self, width: Option<f32>, cx: &mut Context<Self>) {
        match (self.registered, width) {
            (false, None) => return,
            (true, Some(w)) if (w - self.width).abs() < 1. => return,
            _ => {}
        }
        self.registered = width.is_some();
        self.width = width.unwrap_or(0.);
        let id = self.id;
        self.feed
            .update(cx, |feed, cx| feed.set_consumer(id, width, cx));
    }
}

impl Render for MiniSpectrumOverlay {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div().absolute().inset_0();
        if !self.host_visible {
            return root;
        }
        let style = mini_style(effective_style(self.feed.read(cx).style(), cx));
        let slot = self.slot.clone();
        let slot_paint = self.slot.clone();
        let this = cx.entity();
        let feed_prepaint = self.feed.clone();
        let feed_paint = self.feed.clone();
        root.child(
            canvas(
                move |_, _, cx| {
                    let target = slot.get();
                    let width = active_width(true, target);
                    this.update(cx, |this, cx| this.sync_consumer(width, cx));
                    if width.is_some() {
                        feed_prepaint.update(cx, |feed, _| feed.mark_painted());
                    }
                },
                move |_, (), window, cx| {
                    let Some(target) = slot_paint.get() else {
                        return;
                    };
                    let min_width = match target.kind {
                        SlotKind::HeroSpectrum => MIN_WIDTH,
                        SlotKind::PlaylistWaveform => WAVEFORM_MIN_WIDTH,
                    };
                    if f32::from(target.bounds.size.width) < min_width {
                        return;
                    }
                    window.with_content_mask(Some(target.mask), |window| {
                        feed_paint.update(cx, |feed, cx| {
                            if feed.has_demand() {
                                match target.kind {
                                    SlotKind::HeroSpectrum => {
                                        feed.paint_into(style, target.bounds, window, cx);
                                    }
                                    SlotKind::PlaylistWaveform => {
                                        feed.paint_playlist_waveform(target.bounds, window, cx);
                                    }
                                }
                            }
                        });
                    });
                },
            )
            .size_full(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};

    fn target(width: f32) -> SlotTarget {
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(width), px(84.)));
        SlotTarget {
            bounds,
            mask: ContentMask { bounds },
            kind: SlotKind::HeroSpectrum,
        }
    }

    #[test]
    fn styles_with_labels_or_a_cover_become_the_silhouette() {
        for style in [
            SpectrumStyle::Cover,
            SpectrumStyle::Silhouette,
            SpectrumStyle::Zones,
            SpectrumStyle::Analyzer,
        ] {
            assert_eq!(mini_style(style), SpectrumStyle::Silhouette);
        }
        assert_eq!(mini_style(SpectrumStyle::Gutter), SpectrumStyle::Monstercat);
        for style in [
            SpectrumStyle::Monstercat,
            SpectrumStyle::SoundCloud,
            SpectrumStyle::Braindance,
            SpectrumStyle::Wavetrain3D,
            SpectrumStyle::WavetrainRibbon3D,
            SpectrumStyle::WavetrainMesh3D,
        ] {
            assert_eq!(mini_style(style), style);
        }
    }

    #[test]
    fn playlist_waveform_slot_uses_smaller_min_width() {
        let slot = MiniSlot::default();
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(96.), px(24.)));
        slot.record_kind(bounds, ContentMask { bounds }, SlotKind::PlaylistWaveform);
        assert_eq!(active_width(true, slot.get()), Some(96.));
        assert_eq!(active_width(false, slot.get()), None);

        let tiny = Bounds::new(point(px(0.), px(0.)), size(px(20.), px(24.)));
        slot.record_kind(
            tiny,
            ContentMask { bounds: tiny },
            SlotKind::PlaylistWaveform,
        );
        assert_eq!(active_width(true, slot.get()), None);
    }

    #[test]
    fn slot_records_clears_and_filters_by_host_and_min_width() {
        let slot = MiniSlot::default();
        assert_eq!(slot.get(), None);
        assert_eq!(active_width(true, slot.get()), None);

        let narrow = target(MIN_WIDTH - 1.);
        slot.record(narrow.bounds, narrow.mask);
        assert_eq!(active_width(true, slot.get()), None);

        let wide = target(240.);
        slot.record(wide.bounds, wide.mask);
        assert_eq!(active_width(true, slot.get()), Some(240.));
        assert_eq!(active_width(false, slot.get()), None);

        slot.clear();
        assert_eq!(slot.get(), None);
    }
}
