//! What is being *heard*, as opposed to what is being decoded.
//!
//! Decoding runs up to a few seconds ahead of the speaker, across track boundaries. Every
//! time the engine starts writing a track it leaves a mark with the output frame the
//! track begins at; the platform's playback head then says which mark is audible.

use std::collections::VecDeque;

use crate::stream::SourceFormat;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mark {
    /// Output frame, counted from the last flush, where this stretch starts.
    pub frame: u64,
    pub uid: u32,
    /// Position inside the track at `frame`.
    pub start_ms: u64,
    pub format: SourceFormat,
}

#[derive(Debug, Default)]
pub struct Timeline {
    marks: VecDeque<Mark>,
    rate: u32,
}

impl Timeline {
    pub fn reset(&mut self, rate: u32) {
        self.marks.clear();
        self.rate = rate;
    }

    pub fn push(&mut self, mark: Mark) {
        self.marks.push_back(mark);
    }

    /// Forget the marks behind the head and return the audible one if it changed.
    pub fn advance(&mut self, head: u64) -> Option<Mark> {
        let mut changed = None;
        while self.marks.get(1).is_some_and(|next| next.frame <= head) {
            self.marks.pop_front();
            changed = self.marks.front().copied();
        }
        changed
    }

    fn audible(&self, head: u64) -> Option<&Mark> {
        self.marks
            .iter()
            .rev()
            .find(|mark| mark.frame <= head)
            .or_else(|| self.marks.front())
    }

    pub fn position_ms(&self, head: u64) -> Option<u64> {
        let mark = self.audible(head)?;
        Some(mark.start_ms + self.to_ms(head.saturating_sub(mark.frame)))
    }

    pub fn format(&self, head: u64) -> Option<SourceFormat> {
        self.audible(head).map(|mark| mark.format)
    }

    /// The only stretch there is turned out to be this.
    pub fn describe(&mut self, format: SourceFormat) {
        if let Some(mark) = self.marks.front_mut() {
            mark.format = format;
        }
    }

    /// The slots written to the output, starting with the audible one.
    pub fn uids(&self) -> Vec<u32> {
        self.marks.iter().map(|mark| mark.uid).collect()
    }

    /// Time until the head reaches the next mark.
    pub fn until_change_ms(&self, head: u64) -> Option<u64> {
        let next = self.marks.iter().find(|mark| mark.frame > head)?;
        Some(self.to_ms(next.frame - head))
    }

    fn to_ms(&self, frames: u64) -> u64 {
        frames * 1000 / u64::from(self.rate.max(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(frame: u64, uid: u32, start_ms: u64) -> Mark {
        Mark {
            frame,
            uid,
            start_ms,
            format: SourceFormat::default(),
        }
    }

    #[test]
    fn follows_the_head_across_a_gapless_boundary() {
        let mut timeline = Timeline::default();
        timeline.reset(48_000);
        timeline.push(mark(0, 1, 10_000));
        timeline.push(mark(96_000, 2, 0));

        assert_eq!(timeline.position_ms(48_000), Some(11_000));
        assert_eq!(timeline.until_change_ms(48_000), Some(1_000));
        assert_eq!(timeline.advance(48_000), None);

        assert_eq!(timeline.advance(100_800).map(|mark| mark.uid), Some(2));
        assert_eq!(timeline.position_ms(100_800), Some(100));
        assert_eq!(timeline.until_change_ms(100_800), None);
        assert_eq!(timeline.advance(100_800), None);
    }

    #[test]
    fn an_empty_timeline_has_no_position() {
        assert_eq!(Timeline::default().position_ms(5), None);
    }
}
