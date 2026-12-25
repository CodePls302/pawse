//! Whether the next track may be mixed into the end of the current one. The mix itself is
//! the player's.

use std::time::Duration;

use music_library::Track;

use crate::queue::RepeatMode;
use crate::settings::CrossfadeSettings;

/// How long before the fade the next track is armed: time to open it, and
/// for the arm to follow a queue edit before the fade starts.
const ARM_LEAD: Duration = Duration::from_secs(5);

/// What the decision looks at, gathered on the UI thread.
pub struct Situation<'a> {
    pub settings: CrossfadeSettings,
    pub casting: bool,
    pub exclusive: bool,
    pub repeat: RepeatMode,
    pub stop_at_end: bool,
    pub current: &'a Track,
    pub next: Option<&'a Track>,
    pub remaining: Option<Duration>,
}

/// The track to arm and the fade asked for, or `None` when the hand-over must
/// stay as it was: crossfade off, casting (AirPlay and renderers keep their
/// own hand-over), exclusive mode (bit-perfect output is never mixed), repeat
/// one, a stop at the end of the track, nothing next, not yet near the end,
/// or the next track continuing an album that the user keeps gapless.
pub fn next_to_arm<'a>(situation: &Situation<'a>) -> Option<(&'a Track, Duration)> {
    let fade = situation.settings.fade();
    if fade.is_zero()
        || situation.casting
        || situation.exclusive
        || situation.stop_at_end
        || matches!(
            situation.repeat,
            RepeatMode::One | RepeatMode::StopAfterTrack
        )
    {
        return None;
    }
    let next = situation.next?;
    if situation.remaining? > fade + ARM_LEAD {
        return None;
    }
    if situation.settings.keep_albums_gapless && continues_album(situation.current, next) {
        return None;
    }
    Some((next, fade))
}

/// `next` is the track after `current` on the same album (a cue image counts
/// as one album): the next number on the disc or the first of the next disc.
/// Unknown numbers count as following, so a gapless album is never mixed.
pub fn continues_album(current: &Track, next: &Track) -> bool {
    if current.path == next.path {
        return current.is_cue && next.start_offset_ms > current.start_offset_ms;
    }
    let same_album = match (current.album_id, next.album_id) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    };
    if !same_album {
        return false;
    }
    match (current.track_number, next.track_number) {
        (Some(a), Some(b)) => {
            (next.disc_number == current.disc_number && b == a + 1)
                || (next.disc_number == current.disc_number + 1 && b <= 1)
        }
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: i64, album: Option<i64>, disc: i32, number: Option<i32>) -> Track {
        Track {
            id,
            path: format!("/music/{id}.flac"),
            title: String::new(),
            album_id: album,
            track_number: number,
            disc_number: disc,
            duration_ms: Some(240_000),
            year: None,
            cover_art_id: None,
            start_offset_ms: 0,
            liked: false,
            bitrate: None,
            is_cue: false,
            available: true,
        }
    }

    fn cue(id: i64, offset_ms: i32) -> Track {
        Track {
            path: "/music/image.flac".into(),
            start_offset_ms: offset_ms,
            is_cue: true,
            ..track(id, Some(9), 1, Some(id as i32))
        }
    }

    const ON: CrossfadeSettings = CrossfadeSettings {
        secs: 6.,
        keep_albums_gapless: true,
    };

    fn situation<'a>(current: &'a Track, next: &'a Track) -> Situation<'a> {
        Situation {
            settings: ON,
            casting: false,
            exclusive: false,
            repeat: RepeatMode::Off,
            stop_at_end: false,
            current,
            next: Some(next),
            remaining: Some(Duration::from_secs(8)),
        }
    }

    fn armed(situation: &Situation) -> Option<i64> {
        next_to_arm(situation).map(|(track, _)| track.id)
    }

    #[test]
    fn a_track_from_another_album_is_armed_near_the_end() {
        let (a, b) = (track(1, Some(1), 1, Some(5)), track(2, Some(2), 1, Some(1)));
        let s = situation(&a, &b);
        assert_eq!(
            next_to_arm(&s).map(|(t, f)| (t.id, f)),
            Some((2, ON.fade()))
        );
        let early = Situation {
            remaining: Some(ON.fade() + ARM_LEAD + Duration::from_millis(1)),
            ..situation(&a, &b)
        };
        assert_eq!(armed(&early), None);
        let unknown = Situation {
            remaining: None,
            ..situation(&a, &b)
        };
        assert_eq!(armed(&unknown), None);
    }

    #[test]
    fn every_reason_to_keep_the_old_hand_over() {
        let (a, b) = (track(1, Some(1), 1, Some(5)), track(2, Some(2), 1, Some(1)));
        let off = Situation {
            settings: CrossfadeSettings {
                secs: 0.,
                keep_albums_gapless: true,
            },
            ..situation(&a, &b)
        };
        let casting = Situation {
            casting: true,
            ..situation(&a, &b)
        };
        let exclusive = Situation {
            exclusive: true,
            ..situation(&a, &b)
        };
        let repeat_one = Situation {
            repeat: RepeatMode::One,
            ..situation(&a, &b)
        };
        let stop_after = Situation {
            repeat: RepeatMode::StopAfterTrack,
            ..situation(&a, &b)
        };
        let timer = Situation {
            stop_at_end: true,
            ..situation(&a, &b)
        };
        let last = Situation {
            next: None,
            ..situation(&a, &b)
        };
        for s in [off, casting, exclusive, repeat_one, stop_after, timer, last] {
            assert_eq!(armed(&s), None);
        }
        let repeat_all = Situation {
            repeat: RepeatMode::All,
            ..situation(&a, &b)
        };
        assert_eq!(armed(&repeat_all), Some(2));
    }

    #[test]
    fn an_album_played_in_order_stays_gapless_unless_asked() {
        let (a, b) = (track(1, Some(1), 1, Some(5)), track(2, Some(1), 1, Some(6)));
        assert_eq!(armed(&situation(&a, &b)), None);
        let mixed = Situation {
            settings: CrossfadeSettings {
                keep_albums_gapless: false,
                ..ON
            },
            ..situation(&a, &b)
        };
        assert_eq!(armed(&mixed), Some(2));
    }

    #[test]
    fn what_counts_as_continuing_an_album() {
        let five = track(1, Some(1), 1, Some(5));
        assert!(continues_album(&five, &track(2, Some(1), 1, Some(6))));
        assert!(continues_album(&five, &track(2, Some(1), 2, Some(1))));
        assert!(continues_album(&five, &track(2, Some(1), 1, None)));
        assert!(!continues_album(&five, &track(2, Some(1), 1, Some(9))));
        assert!(!continues_album(&five, &track(2, Some(1), 1, Some(4))));
        assert!(!continues_album(&five, &track(2, Some(2), 1, Some(6))));
        assert!(!continues_album(&five, &track(2, None, 1, Some(6))));
        assert!(continues_album(&cue(1, 0), &cue(2, 180_000)));
        assert!(!continues_album(&cue(2, 180_000), &cue(1, 0)));
        assert!(!continues_album(&five, &five), "a one-track repeat");
    }
}
