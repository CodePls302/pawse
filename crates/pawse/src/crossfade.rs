//! Crossfade, the app's half: whether the next track may be mixed into the end
//! of the current one, and keeping the local engine armed with it
//! (`Command::ArmCrossfade`). The mix itself is the engine's
//! (`audio_engine/src/doc.md`, "Crossfade").

use std::sync::atomic::Ordering;
use std::time::Duration;

use app_core::crossfade::{Situation, next_to_arm};
use gpui::{App, Global};

use crate::playback_queue::RepeatMode;
use crate::services::Services;
use crate::settings_store::SettingsStore;

/// What the engine was last told, so an unchanged decision is not resent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sent {
    Nothing,
    Track { id: i64, fade: Duration },
}

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Keep,
    Arm,
    Disarm,
}

/// The arm the engine holds, as far as the app knows. The engine drops its arm
/// on every new track, so after `Loaded` it is unknown and the first decision
/// is always sent, even "nothing": an arm sent for the previous track while
/// its last events were still on their way is cleared that way.
#[derive(Default)]
pub struct Arming {
    /// The queue's current track when the engine loaded it. Decisions wait for
    /// it: until then position events belong to the previous track.
    loaded: Option<i64>,
    sent: Option<Sent>,
}

impl Global for Arming {}

impl Arming {
    pub fn loaded(&mut self, current: Option<i64>) {
        self.loaded = current;
        self.sent = None;
    }

    pub fn unloaded(&mut self) {
        self.loaded = None;
        self.sent = None;
    }

    /// The step for `want` (the next track's id and fade) while `current` is
    /// the queue's current track.
    pub fn decide(&mut self, current: Option<i64>, want: Option<(i64, Duration)>) -> Action {
        if self.loaded.is_none() || self.loaded != current {
            return Action::Keep;
        }
        let target = want.map_or(Sent::Nothing, |(id, fade)| Sent::Track { id, fade });
        if self.sent == Some(target) {
            return Action::Keep;
        }
        self.sent = Some(target);
        match target {
            Sent::Nothing => Action::Disarm,
            Sent::Track { .. } => Action::Arm,
        }
    }

    /// The engine started an armed track. Returns the track that was loaded
    /// when it did; neither is current any more.
    pub fn started(&mut self) -> Option<i64> {
        let loaded = self.loaded;
        self.unloaded();
        loaded
    }
}

fn arming(cx: &mut App) -> &mut Arming {
    cx.default_global::<Arming>()
}

/// `Loaded`: the queue's current track is now the engine's.
pub fn on_loaded(cx: &mut App) {
    let current = cx
        .global::<Services>()
        .playback_queue
        .borrow()
        .current_track()
        .map(|track| track.id);
    arming(cx).loaded(current);
}

/// `Preparing`, `TrackEnded`, `Stopped`, `Error`: no track to arm after.
pub fn on_unloaded(cx: &mut App) {
    arming(cx).unloaded();
}

/// Re-decides with the last known position: after a queue edit, a repeat or
/// shuffle change, or a setting change. Position events do it on their own.
pub fn refresh(cx: &mut App) {
    let services = cx.global::<Services>();
    let position = Duration::from_millis(services.current_position_ms.load(Ordering::Relaxed));
    let duration = Duration::from_millis(services.current_duration_ms.load(Ordering::Relaxed));
    on_position(cx, position, (!duration.is_zero()).then_some(duration));
}

pub fn on_position(cx: &mut App, position: Duration, duration: Option<Duration>) {
    let (current, want) = {
        let services = cx.global::<Services>();
        let queue = services.playback_queue.borrow();
        let current = queue.current_track();
        let want = current.and_then(|current| {
            let situation = Situation {
                settings: cx.global::<SettingsStore>().crossfade(),
                casting: services.player.is_casting(),
                exclusive: services.output.is_exclusive(),
                repeat: queue.repeat(),
                stop_at_end: crate::sleep_timer::stops_at_track_end(cx),
                current,
                next: queue.peek_next().map(|next| &**next),
                remaining: duration.map(|duration| duration.saturating_sub(position)),
            };
            let (next, fade) = next_to_arm(&situation)?;
            let armed = services.player.crossfade_track(next, fade)?;
            Some((next.id, fade, armed))
        });
        (current.map(|track| track.id), want)
    };
    let action = arming(cx).decide(current, want.as_ref().map(|(id, fade, _)| (*id, *fade)));
    let player = &cx.global::<Services>().player;
    match action {
        Action::Keep => {}
        Action::Arm => player.arm_crossfade(want.map(|(_, _, armed)| armed)),
        Action::Disarm => player.arm_crossfade(None),
    }
}

/// What `CrossfadeStarted` does to the queue.
#[derive(Debug, PartialEq, Eq)]
pub enum Advance {
    /// The engine started the queue's next track: move the queue to it.
    Follow,
    /// The user already moved to another track; their own load is on its way
    /// to the engine and replaces the one that started.
    Ignore,
    /// The queue's next track is not the one that started (an edit raced the
    /// fade) or playback should stop: advance as after a natural end.
    Fallback,
}

/// `started`: the id the engine echoed; `loaded`: the track the engine was
/// playing as far as the app knew; `current`/`next`: the queue now.
pub fn advance_kind(
    started: i64,
    loaded: Option<i64>,
    current: Option<i64>,
    next: Option<i64>,
    stop: bool,
) -> Advance {
    if loaded.is_some() && current != loaded {
        Advance::Ignore
    } else if !stop && next == Some(started) {
        Advance::Follow
    } else {
        Advance::Fallback
    }
}

/// `CrossfadeStarted { id }`: the engine plays the armed track `id`. The queue
/// moves to it without starting anything. Otherwise see `Advance`.
pub fn advance(started: i64, cx: &mut App) {
    let loaded = arming(cx).started();
    let stop = crate::sleep_timer::stops_at_track_end(cx);
    let services = cx.global::<Services>().clone();
    let kind = {
        let queue = services.playback_queue.borrow();
        let stop = stop || queue.repeat() == RepeatMode::StopAfterTrack;
        advance_kind(
            started,
            loaded,
            queue.current_track().map(|track| track.id),
            queue.peek_next().map(|track| track.id),
            stop,
        )
    };
    match kind {
        Advance::Follow => {
            if services.playback_queue.borrow_mut().next_track().is_some() {
                services.player.crossfade_started();
                crate::services::save_playback(cx);
            }
        }
        Advance::Ignore => {
            log::info!("crossfade: the user moved on during the fade start");
        }
        Advance::Fallback => {
            log::info!("crossfade: the queue changed under the fade, advancing as usual");
            // The engine is playing the started track, not ended: pause it so
            // a stop-at-end really stops (a load without play keeps a playing
            // engine playing).
            if stop || services.playback_queue.borrow().repeat() == RepeatMode::StopAfterTrack {
                services.player.pause();
            }
            crate::services::advance_on_track_end(cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_hears_each_decision_once_and_the_first_after_a_load_always() {
        let fade = Duration::from_secs(6);
        let mut arming = Arming::default();
        assert_eq!(
            arming.decide(Some(1), Some((2, fade))),
            Action::Keep,
            "nothing loaded"
        );

        arming.loaded(Some(1));
        assert_eq!(
            arming.decide(Some(1), None),
            Action::Disarm,
            "unknown after a load"
        );
        assert_eq!(arming.decide(Some(1), None), Action::Keep);
        assert_eq!(arming.decide(Some(1), Some((2, fade))), Action::Arm);
        assert_eq!(arming.decide(Some(1), Some((2, fade))), Action::Keep);
        assert_eq!(
            arming.decide(Some(1), Some((3, fade))),
            Action::Arm,
            "queue edit"
        );
        assert_eq!(
            arming.decide(Some(1), Some((3, Duration::from_secs(2)))),
            Action::Arm,
            "setting change"
        );
        assert_eq!(arming.decide(Some(1), None), Action::Disarm);
    }

    #[test]
    fn positions_of_the_previous_track_never_arm_the_new_one() {
        let fade = Duration::from_secs(6);
        let mut arming = Arming::default();
        arming.loaded(Some(1));
        assert_eq!(
            arming.decide(Some(5), Some((6, fade))),
            Action::Keep,
            "a click on 5"
        );
        arming.unloaded();
        assert_eq!(arming.decide(Some(5), Some((6, fade))), Action::Keep);
    }

    #[test]
    fn a_started_crossfade_reports_the_loaded_track_and_waits_for_the_next_load() {
        let fade = Duration::from_secs(6);
        let mut arming = Arming::default();
        arming.loaded(Some(1));
        assert_eq!(arming.decide(Some(1), Some((2, fade))), Action::Arm);
        assert_eq!(arming.started(), Some(1));
        assert_eq!(arming.decide(Some(2), Some((3, fade))), Action::Keep);
        arming.loaded(Some(2));
        assert_eq!(arming.decide(Some(2), None), Action::Disarm);
    }

    #[test]
    fn the_queue_follows_only_the_track_the_engine_really_started() {
        // Armed 2 after 1; the engine started 2 and the queue still has 2 next.
        assert_eq!(
            advance_kind(2, Some(1), Some(1), Some(2), false),
            Advance::Follow
        );
        // A late re-arm to 3 was sent, but the engine started 2: the queue now
        // has 3 next, so it must not claim 3 is playing.
        assert_eq!(
            advance_kind(2, Some(1), Some(1), Some(3), false),
            Advance::Fallback
        );
        // The user clicked track 9 just as the fade started: leave the queue.
        assert_eq!(
            advance_kind(2, Some(1), Some(9), Some(10), false),
            Advance::Ignore
        );
        // A stop is due at the end of the track.
        assert_eq!(
            advance_kind(2, Some(1), Some(1), Some(2), true),
            Advance::Fallback
        );
    }
}
