use std::any::Any;

use super::ring::{self, BlockSource};
use super::{CaptureError, Clock, KeepAwake, Microphone, Opened};
use crate::storage::{StorageError, TrackWriter};
use crate::timeline::{Aligner, Gap};

const SYNC_SECONDS: f64 = 5.0;
/// A difference between the clocks beyond this means the computer slept.
const SLEEP_SECONDS: f64 = 1.0;
/// A stream that delivers nothing for this long has stopped, even if it reported no
/// error. It doubles each time, for a microphone that takes long to start.
const STALL_SECONDS: f64 = 5.0;
const MAX_STALL_SECONDS: f64 = 60.0;

/// Whether audio is coming in, and if not, why.
pub struct Status {
    pub recording: bool,
    pub problem: Option<String>,
    /// The loudest sample since the last poll, from 0 to 1.
    pub level: f32,
}

/// What is known to be missing from a finished recording.
pub struct Report {
    pub gaps: Vec<Gap>,
    /// Blocks lost because they arrived faster than they were stored.
    pub overflows: u64,
}

struct Live {
    device: String,
    source: BlockSource,
    stream: Box<dyn Any>,
}

/// Records one track from whatever the default microphone is. Call [`Self::poll`] several
/// times a second, on the thread that made the recorder.
pub struct Recorder<M, C> {
    writer: TrackWriter,
    microphone: M,
    clock: C,
    _hold: Box<dyn Any>,
    aligner: Aligner,
    live: Option<Live>,
    /// Time slept since the start, which the block timestamps leave out.
    slept: f64,
    /// `total - awake` when last looked at.
    clock_difference: f64,
    synced_at: f64,
    /// When the stream last delivered, or was opened.
    heard_at: f64,
    /// A stream went quiet and no audio has arrived since.
    stalled: bool,
    stall_after: f64,
    /// Streams that failed since audio last arrived.
    failures: u32,
    level: f32,
    overflows: u64,
}

impl<M: Microphone, C: Clock> Recorder<M, C> {
    pub fn start(
        writer: TrackWriter,
        mut microphone: M,
        clock: C,
        awake: impl KeepAwake,
    ) -> Result<Self, CaptureError> {
        let started = clock.awake();
        let (live, opened) = open(&mut microphone)?;
        Ok(Self {
            writer,
            microphone,
            _hold: awake.hold(),
            aligner: Aligner::new(started, opened.0, opened.1),
            live: Some(live),
            slept: 0.0,
            clock_difference: clock.total() - clock.awake(),
            synced_at: started,
            heard_at: started,
            stalled: false,
            stall_after: STALL_SECONDS,
            failures: 0,
            level: 0.0,
            clock,
            overflows: 0,
        })
    }

    /// Stores what has arrived and replaces a stream that no longer fits: after the
    /// computer slept, the default input changed, or the stream failed.
    ///
    /// An error means that audio cannot be stored.
    pub fn poll(&mut self) -> Result<Status, CaptureError> {
        self.notice_sleep()?;
        self.drain()?;

        let default = self.microphone.default_device();
        if let Some(live) = &self.live {
            let failed = live.source.failed();
            if failed || default.as_ref().is_some_and(|d| *d != live.device) {
                self.failures += u32::from(failed);
                self.close()?;
            }
        }
        if self.live.is_some() && self.clock.awake() - self.heard_at > self.stall_after {
            self.close()?;
            self.stalled = true;
            self.stall_after = (self.stall_after * 2.0).min(MAX_STALL_SECONDS);
        }
        let mut problem = None;
        if self.live.is_none() {
            match open(&mut self.microphone) {
                Ok((live, (rate, channels))) => {
                    let writer = &mut self.writer;
                    self.aligner
                        .set_format(rate, channels, &mut |s: &[i16]| writer.append(s))?;
                    self.live = Some(live);
                    self.heard_at = self.clock.awake();
                }
                Err(error) => problem = Some(error.to_string()),
            }
        }

        if self.clock.awake() - self.synced_at >= SYNC_SECONDS {
            self.writer.sync()?;
            self.synced_at = self.clock.awake();
        }
        // One failure is put right by reopening. A second in a row means it is not working.
        let silent = self.stalled || self.failures > 1;
        if silent && problem.is_none() {
            problem = Some("the microphone stopped sending audio".to_owned());
        }
        Ok(Status {
            recording: self.live.is_some() && !silent,
            problem,
            level: std::mem::take(&mut self.level),
        })
    }

    pub fn stop(mut self) -> Result<Report, CaptureError> {
        self.notice_sleep()?;
        self.close()?;
        let now = self.clock.awake() + self.slept;
        let writer = &mut self.writer;
        self.aligner
            .end_at(now, &mut |s: &[i16]| writer.append(s))?;
        self.writer.sync()?;
        Ok(Report {
            gaps: self.aligner.gaps().to_vec(),
            overflows: self.overflows,
        })
    }

    /// Closes the stream if the computer slept since the last look.
    fn notice_sleep(&mut self) -> Result<(), StorageError> {
        let difference = self.clock.total() - self.clock.awake();
        let jump = difference - self.clock_difference;
        self.clock_difference = difference;
        if jump > SLEEP_SECONDS {
            // What is queued was captured before sleeping.
            self.close()?;
            self.slept += jump;
        }
        Ok(())
    }

    fn drain(&mut self) -> Result<(), StorageError> {
        let Some(live) = &mut self.live else {
            return Ok(());
        };
        let stored = store(
            &mut live.source,
            &mut self.aligner,
            &mut self.writer,
            self.slept,
        )?;
        if let Some(level) = stored {
            self.level = self.level.max(level);
            self.heard_at = self.clock.awake();
            self.stalled = false;
            self.stall_after = STALL_SECONDS;
            self.failures = 0;
        }
        Ok(())
    }

    /// Stops the stream, then stores what it had delivered.
    fn close(&mut self) -> Result<(), StorageError> {
        let Some(Live {
            mut source, stream, ..
        }) = self.live.take()
        else {
            return Ok(());
        };
        drop(stream);
        self.overflows += source.overflows();
        store(&mut source, &mut self.aligner, &mut self.writer, self.slept)?;
        Ok(())
    }
}

/// Stores the queued blocks. If there were any, returns their loudest sample.
fn store(
    source: &mut BlockSource,
    aligner: &mut Aligner,
    writer: &mut TrackWriter,
    slept: f64,
) -> Result<Option<f32>, StorageError> {
    let mut block = Vec::new();
    let mut level = None;
    while let Some(time) = source.pop(&mut block) {
        aligner.push(time + slept, &block, &mut |s: &[i16]| writer.append(s))?;
        let loudest = block
            .iter()
            .fold(0.0_f32, |most, sample| most.max(sample.abs()));
        level = Some(loudest.max(level.unwrap_or(0.0)).min(1.0));
    }
    Ok(level)
}

/// The new stream and its rate and channels.
fn open(microphone: &mut impl Microphone) -> Result<(Live, (u32, usize)), CaptureError> {
    let (sink, source) = ring::channel();
    let Opened {
        device,
        rate,
        channels,
        stream,
    } = microphone.open(sink)?;
    let live = Live {
        device,
        source,
        stream,
    };
    Ok((live, (rate, channels)))
}
