//! Carries blocks from the audio callback to the recorder without allocating or locking.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use rtrb::{Consumer, Producer, RingBuffer};

/// Ten seconds of 48 kHz stereo.
const SAMPLES: usize = 10 * 48_000 * 2;
const BLOCKS: usize = 4096;

struct Header {
    time: f64,
    len: usize,
}

#[derive(Default)]
struct Flags {
    overflows: AtomicU64,
    failed: AtomicBool,
}

/// The callback's end.
pub struct BlockSink {
    samples: Producer<f32>,
    headers: Producer<Header>,
    flags: Arc<Flags>,
}

/// Lets the error callback report that the stream no longer works.
#[derive(Clone)]
pub struct Failer(Arc<Flags>);

impl Failer {
    pub fn fail(&self) {
        self.0.failed.store(true, Ordering::Release);
    }
}

impl BlockSink {
    /// Queues a block captured at `time`, or counts it as lost if there is no room.
    pub fn push(&mut self, time: f64, samples: &[f32]) {
        if !self.headers.is_full()
            && let Ok(room) = self.samples.write_chunk_uninit(samples.len())
        {
            let len = room.fill_from_iter(samples.iter().copied());
            // Cannot fail: there is room and only this end adds headers.
            let _ = self.headers.push(Header { time, len });
        } else {
            self.flags.overflows.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn fail(&mut self) {
        self.failer().fail();
    }

    pub fn failer(&self) -> Failer {
        Failer(self.flags.clone())
    }
}

/// The recorder's end.
pub(super) struct BlockSource {
    samples: Consumer<f32>,
    headers: Consumer<Header>,
    flags: Arc<Flags>,
}

impl BlockSource {
    /// Puts the oldest queued block into `block` and returns its capture time.
    pub fn pop(&mut self, block: &mut Vec<f32>) -> Option<f64> {
        let header = self.headers.pop().ok()?;
        let queued = self.samples.read_chunk(header.len).ok()?;
        block.clear();
        block.extend(queued);
        Some(header.time)
    }

    pub fn overflows(&self) -> u64 {
        self.flags.overflows.load(Ordering::Relaxed)
    }

    pub fn failed(&self) -> bool {
        self.flags.failed.load(Ordering::Acquire)
    }
}

pub(super) fn channel() -> (BlockSink, BlockSource) {
    let (samples_in, samples_out) = RingBuffer::new(SAMPLES);
    let (headers_in, headers_out) = RingBuffer::new(BLOCKS);
    let flags = Arc::new(Flags::default());
    (
        BlockSink {
            samples: samples_in,
            headers: headers_in,
            flags: flags.clone(),
        },
        BlockSource {
            samples: samples_out,
            headers: headers_out,
            flags,
        },
    )
}
