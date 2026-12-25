//! Stereo at another rate, for an output that knows only one, such as an AirPlay speaker.
//! The phone's own output takes every rate and needs none of this.

use rubato::{FftFixedIn, Resampler as _};

const CHUNK: usize = 1024;

pub struct Resampler {
    inner: FftFixedIn<f32>,
    from: u32,
    to: u32,
    input: [Vec<f32>; 2],
    output: Vec<Vec<f32>>,
    /// Output frames that are only the filter's run-up.
    skip: usize,
    taken: u64,
    given: u64,
}

impl Resampler {
    /// `None` if nothing has to be done, or nothing can be.
    pub fn new(from: u32, to: u32) -> Option<Self> {
        if from == to {
            return None;
        }
        let inner = FftFixedIn::new(from as usize, to as usize, CHUNK, 2, 2)
            .inspect_err(|error| log::error!("no resampler from {from} to {to} Hz: {error}"))
            .ok()?;
        Some(Self {
            output: inner.output_buffer_allocate(true),
            skip: inner.output_delay(),
            inner,
            from,
            to,
            input: Default::default(),
            taken: 0,
            given: 0,
        })
    }

    /// As many frames at the new rate as `frames` last.
    pub fn scaled(&self, frames: u64) -> u64 {
        frames * u64::from(self.to) / u64::from(self.from)
    }

    /// Replace `stereo` with what can be said of it so far.
    pub fn process(&mut self, stereo: &mut Vec<f32>) {
        self.taken += stereo.len() as u64 / 2;
        for [left, right] in stereo.as_chunks::<2>().0 {
            self.input[0].push(*left);
            self.input[1].push(*right);
        }
        stereo.clear();
        self.run(stereo);
    }

    /// What is still inside once the track is over, so that it ends on its last sample.
    pub fn finish(&mut self, stereo: &mut Vec<f32>) {
        stereo.clear();
        let whole = self.scaled(self.taken);
        while self.given < whole {
            let before = self.given;
            for channel in &mut self.input {
                let padded = channel.len().next_multiple_of(CHUNK).max(CHUNK);
                channel.resize(padded, 0.);
            }
            self.run(stereo);
            if self.given == before && self.skip == 0 {
                break;
            }
        }
        let extra = (self.given.saturating_sub(whole) * 2) as usize;
        stereo.truncate(stereo.len().saturating_sub(extra));
        self.given = whole;
    }

    fn run(&mut self, out: &mut Vec<f32>) {
        while self.input[0].len() >= self.inner.input_frames_next() {
            let needed = self.inner.input_frames_next();
            let chunk = [&self.input[0][..needed], &self.input[1][..needed]];
            let made = match self
                .inner
                .process_into_buffer(&chunk, &mut self.output, None)
            {
                Ok((_, made)) => made,
                Err(error) => {
                    log::error!("resampling failed: {error}");
                    0
                }
            };
            for channel in &mut self.input {
                channel.drain(..needed);
            }
            let skipped = self.skip.min(made);
            self.skip -= skipped;
            for frame in skipped..made {
                out.extend([self.output[0][frame], self.output[1][frame]]);
            }
            self.given += (made - skipped) as u64;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_track_keeps_its_length_and_its_place() {
        let mut resampler = Resampler::new(48_000, 44_100).unwrap();
        // A click in the middle of one second, in blocks of an odd size.
        let mut source = vec![0f32; 48_000 * 2];
        source[24_000 * 2] = 1.;
        source[24_000 * 2 + 1] = 1.;
        let mut all = Vec::new();
        for block in source.chunks(1_234) {
            let mut block = block.to_vec();
            resampler.process(&mut block);
            all.extend(block);
        }
        let mut rest = Vec::new();
        resampler.finish(&mut rest);
        all.extend(rest);
        assert_eq!(all.len(), 44_100 * 2);
        let (loudest, _) = (0..44_100)
            .map(|i| (i, all[i * 2].abs()))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        assert!((22_048..=22_052).contains(&loudest), "{loudest}");
    }

    #[test]
    fn a_track_shorter_than_a_chunk_comes_out_whole() {
        let mut resampler = Resampler::new(96_000, 44_100).unwrap();
        let mut block = vec![0.5; 200];
        resampler.process(&mut block);
        assert!(block.is_empty());
        resampler.finish(&mut block);
        assert_eq!(block.len(), 45 * 2);
    }

    #[test]
    fn the_same_rate_needs_nothing() {
        assert!(Resampler::new(44_100, 44_100).is_none());
    }
}
