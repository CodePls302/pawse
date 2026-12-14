//! A small, crisp copy of the spectrum for page headers (the playlist hero):
//! the same feed as Cover view and the backdrop, painted with the user's style
//! and colour by `paint`, in a style that reads at a header's height.

use std::time::{Duration, Instant};

use gpui::{
    App, Context, Entity, EntityId, IntoElement, ParentElement, Render, Styled, Subscription,
    Window, canvas, div,
};

use super::{SpectrumView, effective_style, shared};
use crate::settings_store::SpectrumStyle;

/// Narrower than this the mini spectrum paints nothing (a squeezed header).
pub const MIN_WIDTH: f32 = 120.;
/// A mini spectrum not painted for this long is off screen (scrolled away,
/// its page under another one): it stops redrawing, and after
/// `RELEASE_AFTER` gives the feed back until it is rendered again.
const ON_SCREEN: Duration = Duration::from_millis(500);
const RELEASE_AFTER: Duration = Duration::from_secs(1);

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
        SpectrumStyle::Monstercat | SpectrumStyle::SoundCloud | SpectrumStyle::Braindance => style,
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

/// What the mini spectrum does with the feed, from whether its host wants it
/// live and when it was last painted.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Demand {
    /// Registered with the feed and redrawn on every feed frame.
    Draw,
    /// Registered, but off screen for now: feed frames are not redrawn.
    Hold,
    /// Not registered: not live, or off screen long enough to give it back.
    Release,
}

pub(crate) fn demand(live: bool, painted_at: Option<Instant>, now: Instant) -> Demand {
    if !live {
        return Demand::Release;
    }
    match painted_at.map(|at| now.saturating_duration_since(at)) {
        // just made live and not painted yet: the host is about to paint it
        None => Demand::Draw,
        Some(age) if age < ON_SCREEN => Demand::Draw,
        Some(age) if age < RELEASE_AFTER => Demand::Hold,
        Some(_) => Demand::Release,
    }
}

pub struct MiniSpectrum {
    id: EntityId,
    feed: Option<Entity<SpectrumView>>,
    live: bool,
    registered: bool,
    width: f32,
    painted_at: Option<Instant>,
    _observe: Option<Subscription>,
    _release: Subscription,
}

impl MiniSpectrum {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let id = cx.entity_id();
        let release = cx.on_release(move |this: &mut Self, cx: &mut App| {
            if let Some(feed) = this.feed.take()
                && this.registered
            {
                feed.update(cx, |feed, cx| feed.set_consumer(id, None, cx));
            }
        });
        Self {
            id,
            feed: None,
            live: false,
            registered: false,
            width: 0.,
            painted_at: None,
            _observe: None,
            _release: release,
        }
    }

    /// The host says every render whether it shows the mini spectrum (a
    /// track is playing and `available`); a no-op unless something changed.
    pub fn set_live(&mut self, live: bool, cx: &mut Context<Self>) {
        if live && self.feed.is_none() {
            self.feed = shared(cx);
            self._observe = self
                .feed
                .as_ref()
                .map(|feed| cx.observe(feed, |this: &mut Self, _, cx| this.on_feed_frame(cx)));
        }
        let live = live && self.feed.is_some();
        if live && !self.live {
            // a fresh start counts as a paint: if the host does not lay the
            // mini out (its header is scrolled away), it lets go in a second
            self.painted_at = Some(Instant::now());
        }
        self.live = live;
        self.sync(cx);
    }

    fn on_feed_frame(&mut self, cx: &mut Context<Self>) {
        match demand(self.live, self.painted_at, Instant::now()) {
            Demand::Draw => cx.notify(),
            Demand::Hold => {}
            Demand::Release => self.sync(cx),
        }
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let wanted = demand(self.live, self.painted_at, Instant::now()) != Demand::Release;
        if wanted == self.registered {
            return;
        }
        let Some(feed) = self.feed.clone() else {
            return;
        };
        self.registered = wanted;
        let (id, width) = (self.id, self.width);
        feed.update(cx, |feed, cx| {
            feed.set_consumer(id, wanted.then_some(width), cx);
        });
    }

    fn painted(&mut self, width: f32, cx: &mut Context<Self>) {
        self.painted_at = Some(Instant::now());
        let resized = (width - self.width).abs() >= 1.;
        self.width = width;
        if !self.registered {
            self.sync(cx);
        } else if resized && let Some(feed) = self.feed.clone() {
            let id = self.id;
            feed.update(cx, |feed, cx| feed.set_consumer(id, Some(width), cx));
        }
    }
}

impl Render for MiniSpectrum {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div().size_full();
        let (true, Some(feed)) = (self.live, self.feed.clone()) else {
            return root;
        };
        let style = mini_style(effective_style(feed.read(cx).style(), cx));
        let this = cx.entity();
        let painter = feed.clone();
        root.child(
            canvas(
                move |bounds, _, cx| {
                    let width = f32::from(bounds.size.width);
                    this.update(cx, |this, cx| this.painted(width, cx));
                    feed.update(cx, |feed, _| feed.mark_painted());
                },
                move |bounds, (), window, cx| {
                    if f32::from(bounds.size.width) < MIN_WIDTH {
                        return;
                    }
                    painter.update(cx, |feed, cx| {
                        if feed.is_running() {
                            feed.paint_into(style, bounds, window, cx);
                        }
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
        ] {
            assert_eq!(mini_style(style), style);
        }
    }

    #[test]
    fn a_live_mini_draws_until_it_goes_off_screen_then_gives_the_feed_back() {
        let now = Instant::now();
        assert_eq!(demand(true, None, now), Demand::Draw);
        assert_eq!(demand(true, Some(now), now), Demand::Draw);
        let held = now + ON_SCREEN + Duration::from_millis(10);
        assert_eq!(demand(true, Some(now), held), Demand::Hold);
        let gone = now + RELEASE_AFTER + Duration::from_millis(10);
        assert_eq!(demand(true, Some(now), gone), Demand::Release);
    }

    #[test]
    fn a_mini_that_is_not_live_never_holds_the_feed() {
        let now = Instant::now();
        assert_eq!(demand(false, None, now), Demand::Release);
        assert_eq!(demand(false, Some(now), now), Demand::Release);
    }
}
