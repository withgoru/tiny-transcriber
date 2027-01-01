//! Transcribes the stored tracks of a meeting on a thread of its own.

mod tinyasr_engine;

use std::any::Any;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::thread;

use crate::storage::{MeetingStore, Segment, StorageError, Track, read_chunks, track_samples};

pub use tinyasr_engine::TinyAsr;

/// Turns one track of audio into segments of text.
pub trait Recognizer {
    /// Takes the next 16 kHz mono samples.
    fn push(&mut self, pcm: &[f32]);
    fn finish(&mut self);
    /// The next final segment as (start s, end s, text), if the audio so far completes one.
    fn next_segment(&mut self) -> Option<(f64, f64, String)>;
}

/// Loaded once on the transcription thread; then makes a recognizer for each track.
pub trait Engine: Send + 'static {
    type Model;
    fn load(&self) -> Result<Self::Model, String>;
    /// `phrases` are names and terms to listen for.
    fn recognizer<'m>(
        &self,
        model: &'m Self::Model,
        phrases: &[String],
    ) -> Result<Box<dyn Recognizer + 'm>, String>;
}

enum Event {
    Segment(Segment),
    Progress(f32),
}

struct Job {
    track: Track,
    dir: PathBuf,
    /// Segments up to this time are stored already.
    stored_until: f64,
}

/// Transcribes the tracks under `audio` and stores each segment as soon as it is final.
///
/// Run again after an interruption, it recognizes from the start, which gives the same
/// segments, and stores only those that are not stored yet.
pub fn transcribe_meeting(
    store: &MeetingStore,
    id: i64,
    audio: &Path,
    engine: impl Engine,
    mut on_progress: impl FnMut(f32),
) -> Result<(), String> {
    let text = |error: StorageError| error.to_string();
    let stored = store.segments(id).map_err(text)?;
    let phrases = store.phrases(id).map_err(text)?;
    let jobs: Vec<Job> = [Track::Mic, Track::System]
        .into_iter()
        .map(|track| Job {
            track,
            dir: audio.join(track.dir_name()),
            stored_until: stored
                .iter()
                .filter(|segment| segment.track == track)
                .fold(f64::NEG_INFINITY, |until, segment| until.max(segment.end)),
        })
        .collect();

    let (events, received) = sync_channel(64);
    let worker = thread::Builder::new()
        .name("transcription".to_owned())
        .spawn(move || run(engine, &jobs, &phrases, &events))
        .map_err(|error| format!("cannot start the transcription thread: {error}"))?;

    let mut failure = None;
    for event in received {
        match event {
            Event::Progress(done) => on_progress(done),
            Event::Segment(segment) => {
                if let Err(error) = store.add_segment(id, &segment) {
                    failure = Some(text(error));
                    // Leaving the loop closes the channel, which stops the thread.
                    break;
                }
            }
        }
    }
    let outcome = worker
        .join()
        .unwrap_or_else(|panic| Err(format!("transcription crashed: {}", message(&*panic))));
    failure.map_or(outcome, Err)
}

fn message(panic: &(dyn Any + Send)) -> &str {
    panic
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("unknown error")
}

fn run(
    engine: impl Engine,
    jobs: &[Job],
    phrases: &[String],
    events: &SyncSender<Event>,
) -> Result<(), String> {
    let send = |event| {
        events
            .send(event)
            .map_err(|_| "transcription was stopped".to_owned())
    };
    let text = |error: StorageError| error.to_string();
    let mut total = 0;
    for job in jobs {
        total += track_samples(&job.dir).map_err(text)?;
    }
    if total == 0 {
        // Succeeding would mark the meeting done with an empty transcript, with no way to retry.
        return Err("the meeting has no recorded audio".to_owned());
    }
    send(Event::Progress(0.0))?;
    let model = engine.load()?;
    let mut fed = 0;
    for job in jobs {
        if track_samples(&job.dir).map_err(text)? == 0 {
            continue;
        }
        let mut recognizer = engine.recognizer(&model, phrases)?;
        let drain = |recognizer: &mut dyn Recognizer| {
            while let Some((start, end, words)) = recognizer.next_segment() {
                if end > job.stored_until {
                    send(Event::Segment(Segment {
                        track: job.track,
                        start,
                        end,
                        text: words,
                    }))?;
                }
            }
            Ok::<_, String>(())
        };
        for chunk in read_chunks(&job.dir).map_err(text)? {
            let samples = chunk.map_err(text)?.samples;
            let pcm: Vec<f32> = samples.iter().map(|&s| f32::from(s) / 32768.0).collect();
            recognizer.push(&pcm);
            drain(&mut *recognizer)?;
            fed += pcm.len();
            send(Event::Progress((fed as f32 / total as f32).min(1.0)))?;
        }
        recognizer.finish();
        drain(&mut *recognizer)?;
    }
    send(Event::Progress(1.0))
}
