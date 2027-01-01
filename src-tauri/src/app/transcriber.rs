//! Transcribes one meeting at a time. The meetings in the `transcribing` state are the
//! queue, so nothing queued is lost when the app quits.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use crate::storage::{MeetingState, MeetingStore, StorageError};
use crate::transcription::{Engine, transcribe_meeting};

const FIRST_RETRY: Duration = Duration::from_secs(1);
const LAST_RETRY: Duration = Duration::from_secs(60);

type Progress = Arc<Mutex<Option<(i64, f32)>>>;

pub(super) struct Transcriber {
    wake: Sender<()>,
    progress: Progress,
}

impl Transcriber {
    pub fn start(
        database: &Path,
        meetings_dir: &Path,
        engine: impl Engine + Clone,
    ) -> Result<Self, String> {
        let store = MeetingStore::open(database).map_err(|error| error.to_string())?;
        let meetings_dir: PathBuf = meetings_dir.to_owned();
        let progress = Progress::default();
        let shared = progress.clone();
        let (wake, woken) = channel();
        thread::Builder::new()
            .name("transcription queue".to_owned())
            .spawn(move || {
                let mut retry = FIRST_RETRY;
                let mut failed = false;
                loop {
                    // After a database error, try again without waiting for new work.
                    let woken = if failed {
                        woken.recv_timeout(retry)
                    } else {
                        woken.recv().map_err(RecvTimeoutError::from)
                    };
                    if woken == Err(RecvTimeoutError::Disconnected) {
                        return;
                    }
                    retry = if failed {
                        (retry * 2).min(LAST_RETRY)
                    } else {
                        FIRST_RETRY
                    };
                    failed = drain(&store, &meetings_dir, &engine, &shared).is_err();
                    *shared.lock().unwrap_or_else(PoisonError::into_inner) = None;
                }
            })
            .map_err(|error| format!("cannot start the transcription queue: {error}"))?;
        Ok(Self { wake, progress })
    }

    pub fn wake(&self) {
        // The thread lives as long as this sender.
        let _ = self.wake.send(());
    }

    pub fn progress(&self) -> Option<(i64, f32)> {
        *self.progress.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn drain(
    store: &MeetingStore,
    meetings_dir: &Path,
    engine: &(impl Engine + Clone),
    progress: &Mutex<Option<(i64, f32)>>,
) -> Result<(), StorageError> {
    loop {
        let next = store
            .unfinished()?
            .into_iter()
            .find(|meeting| meeting.state == MeetingState::Transcribing);
        let Some(meeting) = next else {
            return Ok(());
        };
        let id = meeting.id;
        let audio = meetings_dir.join(id.to_string());
        let outcome = transcribe_meeting(store, id, &audio, engine.clone(), |done| {
            *progress.lock().unwrap_or_else(PoisonError::into_inner) = Some((id, done));
        });
        match outcome {
            Ok(()) => store.mark_done(id)?,
            Err(error) => store.mark_failed(id, &error)?,
        }
    }
}
