//! The sleep timer. It keeps no clock: the app says what time it is and when to come back.

use std::time::Duration;

use app_core::settings::SleepTimerSettings;
use app_core::sleep_schedule::{
    end_clock_label, fade_gain, fade_tick, fade_window, next_tick, remaining_label, settled_fade,
    window_opened_on,
};
use chrono::{DateTime, NaiveDate, NaiveDateTime};
use i18n::tools_strings;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Armed {
    /// On the clock that `Moment::uptime` reads.
    Until {
        deadline: Duration,
        auto: bool,
    },
    EndOfTrack,
}

/// When something is asked, on both clocks.
#[derive(Debug, Clone, Copy)]
pub struct Moment {
    pub uptime: Duration,
    pub local: NaiveDateTime,
}

impl Moment {
    /// `local_secs` counts the seconds since 1970 as the wall clock here shows them.
    pub fn new(uptime_ms: u64, local_secs: i64) -> Self {
        Self {
            uptime: Duration::from_millis(uptime_ms),
            local: DateTime::from_timestamp(local_secs, 0)
                .unwrap_or_default()
                .naive_utc(),
        }
    }
}

/// What to do now, and when to ask again.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tick {
    pub volume: f32,
    pub pause: bool,
    pub again: Option<Duration>,
}

const IDLE: Tick = Tick {
    volume: 1.,
    pause: false,
    again: None,
};

#[derive(Debug, Default)]
pub struct SleepTimer {
    armed: Option<Armed>,
    span: Duration,
    fade: Duration,
    /// The night on which the listener turned an automatic timer off.
    suppressed: Option<NaiveDate>,
}

impl SleepTimer {
    pub fn start(&mut self, minutes: u32, now: Moment) {
        self.arm(minutes, false, now);
    }

    fn arm(&mut self, minutes: u32, auto: bool, now: Moment) {
        self.span = Duration::from_secs(u64::from(minutes) * 60);
        self.fade = Duration::ZERO;
        self.armed = Some(Armed::Until {
            deadline: now.uptime + self.span,
            auto,
        });
    }

    pub fn start_end_of_track(&mut self) {
        self.armed = Some(Armed::EndOfTrack);
    }

    pub fn stops_after_track(&self) -> bool {
        self.armed == Some(Armed::EndOfTrack)
    }

    pub fn extend(&mut self, minutes: u32, now: Moment) {
        if let Some(Armed::Until { deadline, .. }) = &mut self.armed {
            *deadline += Duration::from_secs(u64::from(minutes) * 60);
            self.span = deadline.saturating_sub(now.uptime);
        }
    }

    pub fn cancel(&mut self, settings: SleepTimerSettings, now: Moment) {
        if self.armed.take().is_some() {
            self.suppressed = night(settings, now).or(self.suppressed);
        }
    }

    /// Asked when playback starts and whenever the last answer said to.
    pub fn tick(&mut self, settings: SleepTimerSettings, now: Moment, playing: bool) -> Tick {
        if self.armed.is_none()
            && playing
            && settings.auto
            && let Some(night) = night(settings, now)
            && self.suppressed != Some(night)
        {
            self.arm(settings.auto_duration_min, true, now);
        }
        let Some(Armed::Until { deadline, .. }) = self.armed else {
            return IDLE;
        };
        let left = deadline.saturating_sub(now.uptime);
        if left.is_zero() {
            self.armed = None;
            return Tick {
                pause: playing,
                ..IDLE
            };
        }
        if !playing {
            return IDLE;
        }
        let wanted = fade_window(settings.fade_out, settings.fade_secs, self.span);
        self.fade = settled_fade(self.fade, wanted, left);
        let again = if left > self.fade {
            // Nothing to hear until the fade begins, so nothing to wake up for.
            left - self.fade
        } else {
            next_tick(left, self.fade, fade_tick(self.fade))
        };
        Tick {
            volume: fade_gain(left, self.fade),
            pause: false,
            again: Some(again),
        }
    }

    /// `(what is left, when it stops)`; both empty for no timer.
    pub fn label(&self, now: Moment) -> (String, String) {
        let s = tools_strings();
        match self.armed {
            None => (String::new(), s.timer_off.to_string()),
            Some(Armed::EndOfTrack) => (
                s.timer_end_of_track.to_string(),
                s.timer_pauses_after_track.to_string(),
            ),
            Some(Armed::Until { deadline, auto }) => {
                let left = deadline.saturating_sub(now.uptime);
                let mut status = s.timer_pauses_at(&end_clock_label(now.local, left));
                if auto {
                    status = format!("{status} · {}", s.timer_auto_started);
                }
                (remaining_label(left), status)
            }
        }
    }
}

fn night(settings: SleepTimerSettings, now: Moment) -> Option<NaiveDate> {
    window_opened_on(now.local, settings.auto_from_min, settings.auto_until_min)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIDNIGHT: i64 = 1_800_000_000 / 86_400 * 86_400;

    fn at(minute: u64) -> Moment {
        Moment::new(minute * 60_000, MIDNIGHT + minute as i64 * 60)
    }

    fn settings(auto: bool) -> SleepTimerSettings {
        SleepTimerSettings {
            fade_out: true,
            fade_secs: 60,
            auto,
            auto_from_min: 0,
            auto_until_min: 6 * 60,
            auto_duration_min: 30,
        }
    }

    #[test]
    fn sleeps_until_the_fade_and_then_pauses_once() {
        let mut timer = SleepTimer::default();
        timer.start(15, at(0));
        let tick = timer.tick(settings(false), at(0), true);
        assert_eq!(
            (tick.volume, tick.again),
            (1., Some(Duration::from_secs(14 * 60)))
        );
        let mut half = at(14);
        half.uptime += Duration::from_secs(30);
        let tick = timer.tick(settings(false), half, true);
        assert_eq!(tick.volume, 0.25);
        assert!(tick.again <= Some(Duration::from_secs(1)));
        assert!(timer.tick(settings(false), at(15), true).pause);
        assert_eq!(timer.tick(settings(false), at(16), true), IDLE);
    }

    #[test]
    fn a_paused_player_is_not_woken() {
        let mut timer = SleepTimer::default();
        timer.start(15, at(0));
        assert_eq!(timer.tick(settings(false), at(1), false), IDLE);
        assert_eq!(timer.label(at(1)).0, "14:00");
    }

    #[test]
    fn turning_the_automatic_timer_off_lasts_for_the_night() {
        let mut timer = SleepTimer::default();
        assert!(timer.tick(settings(true), at(5), true).again.is_some());
        timer.cancel(settings(true), at(6));
        assert_eq!(timer.tick(settings(true), at(7), true), IDLE);
        let next = Moment::new(0, MIDNIGHT + 86_400);
        assert!(timer.tick(settings(true), next, true).again.is_some());
    }

    #[test]
    fn five_more_minutes() {
        let mut timer = SleepTimer::default();
        timer.start(15, at(0));
        timer.extend(5, at(14));
        assert_eq!(timer.label(at(14)).0, "6:00");
        timer.start_end_of_track();
        assert!(timer.stops_after_track());
    }
}
