//! What the window can ask for: record a meeting, list meetings, read transcripts.
//! Recording and transcription each run on a thread of their own.

mod recording;
mod transcriber;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::Serialize;

use crate::export::{self, Format};
use crate::storage::{MeetingState, MeetingStore, Mode, Segment, StorageError, Track};
use crate::transcription::Engine;

use recording::Active;
pub use recording::{Recording, Silence, Source};
use transcriber::Transcriber;

#[derive(Debug, Serialize)]
pub struct RecordingView {
    pub meeting_id: i64,
    pub seconds: f64,
    /// The loudest sample just heard, from 0 to 1.
    pub level: f32,
    pub silent_seconds: f64,
    /// Why no audio is coming in.
    pub problem: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct MeetingView {
    pub id: i64,
    pub title: String,
    /// Seconds since 1970.
    pub created_at: i64,
    pub state: MeetingState,
    pub error: Option<String>,
    /// From 0 to 1 while this meeting is being transcribed.
    pub progress: Option<f32>,
    /// Audio known to be missing from the recording.
    pub lost_seconds: f64,
}

#[derive(Debug, Serialize)]
pub struct Snapshot {
    pub recording: Option<RecordingView>,
    /// Why the last recording ended by itself.
    pub recording_error: Option<String>,
    /// Newest first.
    pub meetings: Vec<MeetingView>,
}

#[derive(Debug)]
pub struct Export {
    pub file_name: String,
    pub contents: String,
}

struct State {
    store: MeetingStore,
    recording: Option<Active>,
    recording_error: Option<String>,
}

pub struct App {
    meetings_dir: PathBuf,
    source: Source,
    state: Mutex<State>,
    transcriber: Transcriber,
}

/// The recognizer reads no more than this many phrases.
const MAX_PHRASES: usize = 64;

/// The names and terms typed in, separated by line breaks or commas: without blanks or repeats, and only as
/// many as the recognizer reads.
pub fn phrases(text: &str) -> Vec<String> {
    let mut phrases: Vec<String> = Vec::new();
    for line in text.split(['\n', ',']).map(str::trim) {
        if phrases.len() < MAX_PHRASES && !line.is_empty() && !phrases.iter().any(|p| p == line) {
            phrases.push(line.to_owned());
        }
    }
    phrases
}

fn text(error: StorageError) -> String {
    error.to_string()
}

impl App {
    /// Opens the data in `dir` and goes on with what an earlier run left unfinished.
    pub fn open(dir: &Path, engine: impl Engine + Clone, source: Source) -> Result<Self, String> {
        fs::create_dir_all(dir).map_err(|error| error.to_string())?;
        let database = dir.join("meetings.db");
        let meetings_dir = dir.join("meetings");
        let store = MeetingStore::open(&database).map_err(text)?;
        // Nothing is being recorded yet, so these were cut off.
        for meeting in store.unfinished().map_err(text)? {
            if meeting.state == MeetingState::Recording {
                store.finish_recording(meeting.id).map_err(text)?;
            }
        }
        let transcriber = Transcriber::start(&database, &meetings_dir, engine)?;
        transcriber.wake();
        Ok(Self {
            meetings_dir,
            source,
            state: Mutex::new(State {
                store,
                recording: None,
                recording_error: None,
            }),
            transcriber,
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts recording a meeting in a room and returns its id.
    pub fn start(&self, title: &str, names: &str) -> Result<i64, String> {
        let mut state = self.state();
        self.reap(&mut state)?;
        if state.recording.is_some() {
            return Err("a meeting is being recorded already".to_owned());
        }
        state.recording_error = None;
        let id = state.store.create(title, Mode::InPerson).map_err(text)?;
        // Losing the names is no reason not to record.
        let _ = state.store.set_phrases(id, &phrases(names));
        let meeting = self.meetings_dir.join(id.to_string());
        let track = meeting.join(Track::Mic.dir_name());
        match Active::start(id, track.clone(), self.source.clone()) {
            Ok(active) => {
                state.recording = Some(active);
                Ok(id)
            }
            Err(error) => {
                // Only empty directories go: removing fails if there is audio.
                let _ = fs::remove_dir(&track);
                let _ = fs::remove_dir(&meeting);
                state.store.delete_unrecorded(id).map_err(text)?;
                Err(error)
            }
        }
    }

    pub fn stop(&self) -> Result<(), String> {
        let mut state = self.state();
        match state.recording.take() {
            Some(active) => self.end(&mut state, active),
            None => Ok(()),
        }
    }

    /// Passes on meetings that stopped without the database hearing of it.
    fn settle(&self, state: &State) -> Result<(), String> {
        let active = state.recording.as_ref().map(|active| active.meeting_id);
        for meeting in state.store.unfinished().map_err(text)? {
            if meeting.state == MeetingState::Recording
                && Some(meeting.id) != active
                // If the database still refuses, the next look tries again.
                && state.store.finish_recording(meeting.id).is_ok()
            {
                self.transcriber.wake();
            }
        }
        Ok(())
    }

    /// Ends a recording whose thread gave up.
    fn reap(&self, state: &mut State) -> Result<(), String> {
        match state.recording.take() {
            Some(active) if active.has_ended() => self.end(state, active),
            running => {
                state.recording = running;
                Ok(())
            }
        }
    }

    fn end(&self, state: &mut State, active: Active) -> Result<(), String> {
        let id = active.meeting_id;
        let outcome = active.finish();
        state.recording_error = outcome.error;
        let saved = outcome.report.map_or(Ok(()), |report| {
            state.store.save_report(id, Track::Mic, &report)
        });
        // Whatever went wrong, what was recorded gets transcribed.
        state.store.finish_recording(id).map_err(text)?;
        self.transcriber.wake();
        saved.map_err(text)
    }

    pub fn snapshot(&self) -> Result<Snapshot, String> {
        let mut state = self.state();
        self.reap(&mut state)?;
        self.settle(&state)?;
        let progress = self.transcriber.progress();
        let mut meetings = Vec::new();
        for meeting in state.store.meetings().map_err(text)? {
            meetings.push(MeetingView {
                progress: progress
                    .filter(|(id, _)| *id == meeting.id)
                    .map(|(_, done)| done),
                lost_seconds: state.store.lost_seconds(meeting.id).map_err(text)?,
                id: meeting.id,
                title: meeting.title,
                created_at: meeting.created_at,
                state: meeting.state,
                error: meeting.error,
            });
        }
        Ok(Snapshot {
            recording: state.recording.as_ref().map(Active::view),
            recording_error: state.recording_error.clone(),
            meetings,
        })
    }

    pub fn transcript(&self, id: i64) -> Result<Vec<Segment>, String> {
        self.state().store.segments(id).map_err(text)
    }

    /// The transcript as a file to save. `date` says when the meeting was, as the
    /// window shows it.
    pub fn export(&self, id: i64, format: Format, date: &str) -> Result<Export, String> {
        let state = self.state();
        let meeting = state
            .store
            .meetings()
            .map_err(text)?
            .into_iter()
            .find(|meeting| meeting.id == id)
            .ok_or_else(|| "the meeting is gone".to_owned())?;
        let segments = state.store.segments(id).map_err(text)?;
        Ok(Export {
            file_name: export::file_name(&meeting.title, format),
            contents: export::render(&meeting.title, date, meeting.mode, &segments, format),
        })
    }

    /// Transcribes a failed meeting again.
    pub fn retry(&self, id: i64) -> Result<(), String> {
        self.state().store.retry(id).map_err(text)?;
        self.transcriber.wake();
        Ok(())
    }
}
