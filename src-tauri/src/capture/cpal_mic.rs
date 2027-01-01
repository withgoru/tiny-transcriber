//! The OS adapter for the microphone. Checked by hand on a Mac, not by tests.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, SampleFormat};

use super::{BlockSink, CaptureError, Clock, Microphone, Opened, SystemClock};

pub struct CpalMicrophone {
    clock: SystemClock,
}

impl CpalMicrophone {
    /// `clock` stamps the blocks, so give the recorder the same one.
    pub fn new(clock: SystemClock) -> Self {
        Self { clock }
    }
}

fn text(error: cpal::Error) -> CaptureError {
    CaptureError::Device(error.to_string())
}

impl Microphone for CpalMicrophone {
    fn default_device(&mut self) -> Option<String> {
        let device = cpal::default_host().default_input_device()?;
        device.id().ok().map(|id| id.to_string())
    }

    fn open(&mut self, mut sink: BlockSink) -> Result<Opened, CaptureError> {
        let device = cpal::default_host()
            .default_input_device()
            .ok_or(CaptureError::NoMicrophone)?;
        let id = device.id().map_err(text)?.to_string();
        // The device's own format: asking for another would reconfigure the device.
        let config = device.default_input_config().map_err(text)?;
        if config.sample_format() != SampleFormat::F32 {
            return Err(CaptureError::Device(format!(
                "unsupported sample format {}",
                config.sample_format()
            )));
        }
        let clock = self.clock;
        let failer = sink.failer();
        let stream = device
            .build_input_stream(
                config.config(),
                move |samples: &[f32], info: &cpal::InputCallbackInfo| {
                    let timestamp = info.timestamp();
                    let age = timestamp.callback.duration_since(timestamp.capture);
                    sink.push(clock.awake() - age.as_secs_f64(), samples);
                },
                move |error: cpal::Error| {
                    let harmless = matches!(
                        error.kind(),
                        ErrorKind::Xrun | ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied
                    );
                    if !harmless {
                        failer.fail();
                    }
                },
                None,
            )
            .map_err(text)?;
        stream.play().map_err(text)?;
        Ok(Opened {
            device: id,
            rate: config.sample_rate(),
            channels: config.channels().into(),
            stream: Box::new(stream),
        })
    }
}
