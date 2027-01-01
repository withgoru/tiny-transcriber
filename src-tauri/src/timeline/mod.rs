//! Puts captured audio on the meeting's common timeline as 16 kHz mono.
//!
//! Sample `n` of a track is what was heard `n / 16000` seconds after the meeting started.
//! The capture timestamps say where audio belongs, not the number of samples: devices
//! start late, stop for a while, and run on clocks that drift apart.

mod resample;

use resample::Kernel;

const OUT_RATE: f64 = 16_000.0;
/// A jump in the timestamps beyond this is lost or repeated audio, not jitter.
const GAP_SECONDS: f64 = 0.1;
/// A timestamp this far from the expected one is nonsense, in either direction: filling up
/// to it would fill the disk, and going back to it would lose everything that follows.
const MAX_JUMP_SECONDS: f64 = 24.0 * 3600.0;
/// How fast a difference between the timestamps and the sample count is evened out.
const CORRECTION_SECONDS: f64 = 10.0;
const MAX_CORRECTION: f64 = 0.002;

/// A stretch of silence put in because there was no audio, in 16 kHz samples.
#[derive(Clone, Debug, PartialEq)]
pub struct Gap {
    pub start: u64,
    pub len: u64,
}

/// Aligns the blocks of one track. The audio comes out through `write`.
pub struct Aligner {
    meeting_start: f64,
    rate: f64,
    channels: usize,
    kernel: Kernel,
    written: u64,
    gaps: Vec<Gap>,
    // The current uninterrupted stretch of input.
    buffer: Vec<f32>,
    /// Where `buffer[0]` is in the stretch.
    dropped: usize,
    /// Where in the stretch the next output sample is taken from.
    position: f64,
    /// Input samples per output sample, close to `rate / 16000`.
    step: f64,
    /// The timestamp the next block should have, in seconds since the meeting started.
    next_time: Option<f64>,
}

impl Aligner {
    /// `meeting_start` is on the same clock as the block timestamps, in seconds.
    pub fn new(meeting_start: f64, rate: u32, channels: usize) -> Self {
        let rate = f64::from(rate.max(1));
        Self {
            meeting_start,
            rate,
            channels: channels.max(1),
            kernel: Kernel::new(OUT_RATE / rate),
            written: 0,
            gaps: Vec::new(),
            buffer: Vec::new(),
            dropped: 0,
            position: 0.0,
            step: rate / OUT_RATE,
            next_time: None,
        }
    }

    /// Takes interleaved samples whose first frame was captured at `time`.
    ///
    /// After `write` fails, stop using the aligner: it no longer knows what was stored.
    pub fn push<E>(
        &mut self,
        time: f64,
        input: &[f32],
        write: &mut impl FnMut(&[i16]) -> Result<(), E>,
    ) -> Result<(), E> {
        let expected = self.next_time.unwrap_or(0.0);
        let mut time = time - self.meeting_start;
        if !time.is_finite() || (time - expected).abs() > MAX_JUMP_SECONDS {
            time = expected;
        }
        // How far off the output would be, in samples. Losses too small to show between
        // two blocks add up here.
        let landing = self.written as f64 + (self.received() as f64 - self.position) / self.step;
        let error = time * OUT_RATE - landing;
        if self.next_time.is_none()
            || (time - expected).abs() > GAP_SECONDS
            || error.abs() > GAP_SECONDS * OUT_RATE
        {
            self.start_stretch(time, write)?;
        } else {
            let correction =
                (error / (CORRECTION_SECONDS * OUT_RATE)).clamp(-MAX_CORRECTION, MAX_CORRECTION);
            self.step = self.rate / OUT_RATE * (1.0 - correction);
        }

        let frames = input.chunks_exact(self.channels);
        self.next_time = Some(time + frames.len() as f64 / self.rate);
        let channels = self.channels as f32;
        self.buffer
            .extend(frames.map(|frame| frame.iter().sum::<f32>() / channels));
        let complete = self.received() as f64 - self.kernel.half_width();
        self.emit(complete, write)
    }

    /// For a stream with another format. The timeline goes on from where it is.
    pub fn set_format<E>(
        &mut self,
        rate: u32,
        channels: usize,
        write: &mut impl FnMut(&[i16]) -> Result<(), E>,
    ) -> Result<(), E> {
        self.finish(write)?;
        let rate = f64::from(rate.max(1));
        self.rate = rate;
        self.channels = channels.max(1);
        self.kernel = Kernel::new(OUT_RATE / rate);
        self.step = rate / OUT_RATE;
        self.buffer.clear();
        self.dropped = 0;
        self.position = 0.0;
        Ok(())
    }

    /// Writes what is still held back. Call it when the track ends.
    pub fn finish<E>(&mut self, write: &mut impl FnMut(&[i16]) -> Result<(), E>) -> Result<(), E> {
        self.emit(self.received() as f64, write)
    }

    /// Ends the track at `time`, on the clock of the block timestamps. Audio that did not
    /// arrive before then is recorded as a gap.
    pub fn end_at<E>(
        &mut self,
        time: f64,
        write: &mut impl FnMut(&[i16]) -> Result<(), E>,
    ) -> Result<(), E> {
        self.finish(write)?;
        let time = time - self.meeting_start;
        let missing = time * OUT_RATE - self.written as f64;
        let believable = (GAP_SECONDS * OUT_RATE..=MAX_JUMP_SECONDS * OUT_RATE).contains(&missing);
        if believable {
            self.fill_to(time, write)?;
        }
        Ok(())
    }

    pub fn gaps(&self) -> &[Gap] {
        &self.gaps
    }

    fn received(&self) -> usize {
        self.dropped + self.buffer.len()
    }

    fn start_stretch<E>(
        &mut self,
        time: f64,
        write: &mut impl FnMut(&[i16]) -> Result<(), E>,
    ) -> Result<(), E> {
        self.finish(write)?;
        self.fill_to(time, write)?;
        self.buffer.clear();
        self.dropped = 0;
        self.step = self.rate / OUT_RATE;
        // Past the start of the block if its time is already written.
        self.position = (self.written as f64 - time * OUT_RATE) * self.step;
        Ok(())
    }

    /// Writes silence up to `time` seconds into the meeting, if it is not written yet.
    fn fill_to<E>(
        &mut self,
        time: f64,
        write: &mut impl FnMut(&[i16]) -> Result<(), E>,
    ) -> Result<(), E> {
        let target = (time * OUT_RATE).round().max(0.0) as u64;
        let Some(silence) = target.checked_sub(self.written).filter(|&len| len > 0) else {
            return Ok(());
        };
        // Half the limit, so that rounding cannot hide a loss that reached it.
        if silence as f64 > GAP_SECONDS * OUT_RATE / 2.0 {
            self.gaps.push(Gap {
                start: self.written,
                len: silence,
            });
        }
        let zeros = [0; OUT_RATE as usize];
        let mut left = silence;
        while left > 0 {
            let now = left.min(zeros.len() as u64);
            write(&zeros[..now as usize])?;
            left -= now;
        }
        self.written = target;
        Ok(())
    }

    /// Writes the output samples taken from before `end` in the input.
    fn emit<E>(
        &mut self,
        end: f64,
        write: &mut impl FnMut(&[i16]) -> Result<(), E>,
    ) -> Result<(), E> {
        let mut out = Vec::new();
        while self.position < end {
            let value = self
                .kernel
                .sample(&self.buffer, self.position - self.dropped as f64);
            out.push((value * 32768.0).round() as i16);
            self.position += self.step;
        }
        self.written += out.len() as u64;
        let used = (self.position - self.kernel.half_width()).max(0.0) as usize;
        let drop = used.saturating_sub(self.dropped).min(self.buffer.len());
        self.buffer.drain(..drop);
        self.dropped += drop;
        if out.is_empty() { Ok(()) } else { write(&out) }
    }
}
