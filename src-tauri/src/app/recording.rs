use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::RecordingView;
use crate::capture::{CaptureError, Clock, Microphone, Recorder, Report, Status};
use crate::storage::TrackWriter;

const POLL: Duration = Duration::from_millis(100);
/// A peak below this is taken for silence.
const AUDIBLE: f32 = 0.005;

/// A recording in progress. It stays on the thread that started it.
pub trait Recording {
    fn poll(&mut self) -> Result<Status, CaptureError>;
    fn stop(self: Box<Self>) -> Result<Report, CaptureError>;
}

impl<M: Microphone, C: Clock> Recording for Recorder<M, C> {
    fn poll(&mut self) -> Result<Status, CaptureError> {
        Recorder::poll(self)
    }

    fn stop(self: Box<Self>) -> Result<Report, CaptureError> {
        Recorder::stop(*self)
    }
}

/// Starts recording into a track.
pub type Source =
    Arc<dyn Fn(TrackWriter) -> Result<Box<dyn Recording>, CaptureError> + Send + Sync>;

/// How long it has been since something was heard.
pub struct Silence {
    heard_at: f64,
}

impl Silence {
    pub fn new(now: f64) -> Self {
        Self { heard_at: now }
    }

    /// Takes the level just heard and returns the seconds of silence up to `now`.
    pub fn update(&mut self, level: f32, now: f64) -> f64 {
        if level >= AUDIBLE {
            self.heard_at = now;
        }
        now - self.heard_at
    }
}

#[derive(Clone, Default)]
struct Live {
    level: f32,
    silent_seconds: f64,
    problem: Option<String>,
}

pub(super) struct Outcome {
    pub report: Option<Report>,
    pub error: Option<String>,
}

pub(super) struct Active {
    pub meeting_id: i64,
    started: Instant,
    live: Arc<Mutex<Live>>,
    stop: Sender<()>,
    thread: JoinHandle<Outcome>,
}

impl Active {
    pub fn start(meeting_id: i64, track: PathBuf, source: Source) -> Result<Self, String> {
        let live = Arc::new(Mutex::new(Live::default()));
        let shared = live.clone();
        let (stop, stopped) = channel();
        let (ready, started) = channel();
        let thread = thread::Builder::new()
            .name("recording".to_owned())
            .spawn(move || {
                let recording = TrackWriter::create(&track)
                    .map_err(CaptureError::from)
                    .and_then(|writer| source(writer));
                match recording {
                    Ok(recording) => {
                        let _ = ready.send(Ok(()));
                        run(recording, &stopped, &shared)
                    }
                    Err(error) => {
                        let _ = ready.send(Err(error.to_string()));
                        Outcome {
                            report: None,
                            error: None,
                        }
                    }
                }
            })
            .map_err(|error| format!("cannot start the recording thread: {error}"))?;
        started
            .recv()
            .map_err(|_| "the recording thread stopped".to_owned())??;
        Ok(Self {
            meeting_id,
            started: Instant::now(),
            live,
            stop,
            thread,
        })
    }

    pub fn has_ended(&self) -> bool {
        self.thread.is_finished()
    }

    pub fn finish(self) -> Outcome {
        // Fails if the thread has ended by itself.
        let _ = self.stop.send(());
        self.thread.join().unwrap_or_else(|_| Outcome {
            report: None,
            error: Some("recording crashed".to_owned()),
        })
    }

    pub fn view(&self) -> RecordingView {
        let live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
        RecordingView {
            meeting_id: self.meeting_id,
            seconds: self.started.elapsed().as_secs_f64(),
            level: live.level,
            silent_seconds: live.silent_seconds,
            problem: live.problem.clone(),
        }
    }
}

fn run(mut recording: Box<dyn Recording>, stopped: &Receiver<()>, live: &Mutex<Live>) -> Outcome {
    let started = Instant::now();
    let mut silence = Silence::new(0.0);
    let mut error = None;
    while let Err(RecvTimeoutError::Timeout) = stopped.recv_timeout(POLL) {
        match recording.poll() {
            Ok(status) => {
                let silent_seconds = silence.update(status.level, started.elapsed().as_secs_f64());
                *live.lock().unwrap_or_else(PoisonError::into_inner) = Live {
                    level: status.level,
                    silent_seconds,
                    problem: status.problem,
                };
            }
            Err(failure) => {
                error = Some(failure.to_string());
                break;
            }
        }
    }
    match recording.stop() {
        Ok(report) => Outcome {
            report: Some(report),
            error,
        },
        Err(failure) => Outcome {
            report: None,
            error: error.or_else(|| Some(failure.to_string())),
        },
    }
}
