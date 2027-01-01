//! Records the microphone to a track. The OS calls are behind the traits here, in
//! `cpal_mic` and `system`.

mod cpal_mic;
mod recorder;
mod ring;
mod system;

use std::any::Any;

use crate::storage::StorageError;

pub use cpal_mic::CpalMicrophone;
pub use recorder::{Recorder, Report, Status};
pub use ring::{BlockSink, Failer};
pub use system::{AppNapGuard, SystemClock};

#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("no microphone")]
    NoMicrophone,
    #[error("cannot record from the microphone: {0}")]
    Device(String),
    #[error(transparent)]
    Storage(#[from] StorageError),
}

/// A running input stream.
pub struct Opened {
    pub device: String,
    pub rate: u32,
    pub channels: usize,
    /// Dropping it stops the stream.
    pub stream: Box<dyn Any>,
}

pub trait Microphone {
    /// The input the system uses now.
    fn default_device(&mut self) -> Option<String>;
    /// Starts capturing from the default input into `sink`.
    fn open(&mut self, sink: BlockSink) -> Result<Opened, CaptureError>;
}

/// Seconds on the clock that stamps the blocks.
pub trait Clock {
    /// Stands still while the computer sleeps.
    fn awake(&self) -> f64;
    /// Goes on while the computer sleeps.
    fn total(&self) -> f64;
}

pub trait KeepAwake {
    /// Prevents idle sleep and App Nap until the result is dropped.
    fn hold(&self) -> Box<dyn Any>;
}
