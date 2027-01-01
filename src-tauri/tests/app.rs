use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tiny_transcriber_lib::app::{App, MeetingView, Recording, Silence, Source};
use tiny_transcriber_lib::capture::{CaptureError, Report, Status};
use tiny_transcriber_lib::export::Format;
use tiny_transcriber_lib::storage::{
    MeetingState, MeetingStore, Mode, StorageError, Track, TrackWriter,
};
use tiny_transcriber_lib::timeline::Gap;
use tiny_transcriber_lib::transcription::{Engine, Recognizer};

const RATE: usize = 16_000;

/// One segment of text for a track. It can be made to wait or to fail.
#[derive(Clone, Default)]
struct Fake {
    /// Transcription waits for a message here, if there is a receiver.
    gate: Arc<Mutex<Option<Receiver<()>>>>,
    broken: Arc<AtomicBool>,
    phrases: Arc<Mutex<Vec<String>>>,
}

impl Engine for Fake {
    type Model = ();

    fn load(&self) -> Result<(), String> {
        if let Some(gate) = &*self.gate.lock().unwrap() {
            gate.recv_timeout(Duration::from_secs(10)).unwrap();
        }
        if self.broken.load(Ordering::SeqCst) {
            return Err("model is broken".to_owned());
        }
        Ok(())
    }

    fn recognizer<'m>(
        &self,
        _: &'m (),
        phrases: &[String],
    ) -> Result<Box<dyn Recognizer + 'm>, String> {
        *self.phrases.lock().unwrap() = phrases.to_vec();
        Ok(Box::new(Once(true)))
    }
}

struct Once(bool);

impl Recognizer for Once {
    fn push(&mut self, _: &[f32]) {}

    fn finish(&mut self) {}

    fn next_segment(&mut self) -> Option<(f64, f64, String)> {
        std::mem::take(&mut self.0).then(|| (0.0, 1.0, "안녕하세요".to_owned()))
    }
}

struct FakeRecording {
    disk_full: bool,
}

impl Recording for FakeRecording {
    fn poll(&mut self) -> Result<Status, CaptureError> {
        if self.disk_full {
            return Err(StorageError::DiskFull.into());
        }
        Ok(Status {
            recording: true,
            problem: None,
            level: 0.5,
        })
    }

    fn stop(self: Box<Self>) -> Result<Report, CaptureError> {
        Ok(Report {
            gaps: vec![Gap {
                start: 0,
                len: 2 * RATE as u64,
            }],
            overflows: 1,
        })
    }
}

/// Records one second of audio as soon as it starts.
fn microphone(disk_full: bool) -> Source {
    Arc::new(move |mut writer: TrackWriter| {
        writer.append(&vec![1; RATE])?;
        Ok(Box::new(FakeRecording { disk_full }) as Box<dyn Recording>)
    })
}

fn no_microphone() -> Source {
    Arc::new(|_| Err(CaptureError::NoMicrophone))
}

fn open(dir: &Path, engine: Fake, source: Source) -> App {
    App::open(dir, engine, source).unwrap()
}

fn meetings(app: &App) -> Vec<MeetingView> {
    app.snapshot().unwrap().meetings
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < Duration::from_secs(10), "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn wait_for(app: &App, id: i64, state: MeetingState) {
    wait_until("the meeting does not reach its state", || {
        meetings(app).iter().any(|m| m.id == id && m.state == state)
    });
}

#[test]
fn records_a_meeting_and_transcribes_it_after_stopping() {
    let dir = tempfile::tempdir().unwrap();
    let app = open(dir.path(), Fake::default(), microphone(false));

    let id = app.start("주간 회의", "").unwrap();
    wait_until("no level", || {
        app.snapshot()
            .unwrap()
            .recording
            .is_some_and(|r| r.meeting_id == id && r.level == 0.5)
    });
    app.stop().unwrap();

    wait_for(&app, id, MeetingState::Done);
    assert!(app.snapshot().unwrap().recording.is_none());
    assert_eq!(meetings(&app)[0].title, "주간 회의");
    assert_eq!(meetings(&app)[0].lost_seconds, 2.0);
    let transcript = app.transcript(id).unwrap();
    assert_eq!(transcript[0].text, "안녕하세요");
}

#[test]
fn records_a_new_meeting_while_the_last_one_is_transcribed() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Fake::default();
    let (release, gate): (Sender<()>, _) = channel();
    *engine.gate.lock().unwrap() = Some(gate);
    let app = open(dir.path(), engine, microphone(false));
    let first = app.start("first", "").unwrap();
    app.stop().unwrap();

    let second = app.start("second", "").unwrap();

    assert_eq!(meetings(&app)[1].state, MeetingState::Transcribing);
    assert_eq!(meetings(&app)[0].state, MeetingState::Recording);
    app.stop().unwrap();
    release.send(()).unwrap();
    release.send(()).unwrap();
    wait_for(&app, first, MeetingState::Done);
    wait_for(&app, second, MeetingState::Done);
}

#[test]
fn records_only_one_meeting_at_a_time() {
    let dir = tempfile::tempdir().unwrap();
    let app = open(dir.path(), Fake::default(), microphone(false));
    app.start("first", "").unwrap();

    assert!(app.start("second", "").is_err());
    assert_eq!(meetings(&app).len(), 1);
}

#[test]
fn shows_a_failed_transcription_and_retries_it() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Fake::default();
    engine.broken.store(true, Ordering::SeqCst);
    let app = open(dir.path(), engine.clone(), microphone(false));
    let id = app.start("meeting", "").unwrap();
    app.stop().unwrap();
    wait_for(&app, id, MeetingState::Failed);
    assert_eq!(meetings(&app)[0].error.as_deref(), Some("model is broken"));

    engine.broken.store(false, Ordering::SeqCst);
    app.retry(id).unwrap();

    wait_for(&app, id, MeetingState::Done);
}

#[test]
fn transcribes_a_recording_that_was_cut_off_when_the_app_starts() {
    let dir = tempfile::tempdir().unwrap();
    let id = {
        let store = MeetingStore::open(&dir.path().join("meetings.db")).unwrap();
        let id = store.create("cut off", Mode::InPerson).unwrap();
        let track = dir
            .path()
            .join(format!("meetings/{id}/{}", Track::Mic.dir_name()));
        TrackWriter::create(&track)
            .unwrap()
            .append(&[1; RATE])
            .unwrap();
        id
    };

    let app = open(dir.path(), Fake::default(), microphone(false));

    wait_for(&app, id, MeetingState::Done);
}

#[test]
fn leaves_no_meeting_behind_when_recording_cannot_start() {
    let dir = tempfile::tempdir().unwrap();
    let app = open(dir.path(), Fake::default(), no_microphone());

    let error = app.start("meeting", "").unwrap_err();

    assert!(error.contains("no microphone"), "{error}");
    assert!(meetings(&app).is_empty());
}

#[test]
fn ends_the_recording_and_says_why_when_audio_cannot_be_stored() {
    let dir = tempfile::tempdir().unwrap();
    let app = open(dir.path(), Fake::default(), microphone(true));
    let id = app.start("meeting", "").unwrap();

    wait_for(&app, id, MeetingState::Done);

    let snapshot = app.snapshot().unwrap();
    assert!(snapshot.recording.is_none());
    assert!(snapshot.recording_error.unwrap().contains("disk is full"));
}

#[test]
fn measures_how_long_the_microphone_has_been_silent() {
    let mut silence = Silence::new(10.0);

    assert_eq!(silence.update(0.001, 12.0), 2.0);
    assert_eq!(silence.update(0.2, 13.0), 0.0);
    assert_eq!(silence.update(0.0, 30.0), 17.0);
}

fn keys(value: &serde_json::Value) -> Vec<&str> {
    value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect()
}

/// The window reads these names (src/lib/api.ts).
#[test]
fn sends_the_window_the_fields_it_reads() {
    let dir = tempfile::tempdir().unwrap();
    let app = open(dir.path(), Fake::default(), microphone(false));
    let id = app.start("meeting", "").unwrap();
    let recording = serde_json::to_value(app.snapshot().unwrap()).unwrap();
    app.stop().unwrap();
    wait_for(&app, id, MeetingState::Done);
    let transcript = serde_json::to_value(app.transcript(id).unwrap()).unwrap();

    assert_eq!(
        keys(&recording),
        ["meetings", "recording", "recording_error"]
    );
    assert_eq!(
        keys(&recording["recording"]),
        [
            "level",
            "meeting_id",
            "problem",
            "seconds",
            "silent_seconds"
        ]
    );
    assert_eq!(
        keys(&recording["meetings"][0]),
        [
            "created_at",
            "error",
            "id",
            "lost_seconds",
            "progress",
            "state",
            "title"
        ]
    );
    assert_eq!(recording["meetings"][0]["state"], "recording");
    assert_eq!(keys(&transcript[0]), ["end_s", "start_s", "text", "track"]);
    assert_eq!(transcript[0]["track"], "mic");
}

/// Makes the database refuse to move a meeting into `state`.
fn refuse(dir: &Path, state: &str) -> rusqlite::Connection {
    let db = rusqlite::Connection::open(dir.join("meetings.db")).unwrap();
    db.execute_batch(&format!(
        "CREATE TRIGGER refuse BEFORE UPDATE ON meetings WHEN NEW.state = '{state}'
         BEGIN SELECT RAISE(ABORT, 'refused'); END;"
    ))
    .unwrap();
    db
}

fn allow(db: &rusqlite::Connection) {
    db.execute_batch("DROP TRIGGER refuse").unwrap();
}

#[test]
fn does_not_leave_a_stopped_meeting_recording_after_a_database_error() {
    let dir = tempfile::tempdir().unwrap();
    let app = open(dir.path(), Fake::default(), microphone(false));
    let id = app.start("meeting", "").unwrap();
    let db = refuse(dir.path(), "transcribing");

    assert!(app.stop().is_err());
    allow(&db);

    wait_for(&app, id, MeetingState::Done);
}

#[test]
fn tries_again_when_the_result_of_a_transcription_cannot_be_stored() {
    let dir = tempfile::tempdir().unwrap();
    let app = open(dir.path(), Fake::default(), microphone(false));
    let id = app.start("meeting", "").unwrap();
    let db = refuse(dir.path(), "done");
    app.stop().unwrap();
    wait_until("no transcript", || !app.transcript(id).unwrap().is_empty());
    std::thread::sleep(Duration::from_millis(100));

    allow(&db);

    wait_for(&app, id, MeetingState::Done);
}

#[test]
fn exports_the_transcript_of_a_meeting() {
    let dir = tempfile::tempdir().unwrap();
    let app = open(dir.path(), Fake::default(), microphone(false));
    let id = app.start("주간 회의", "").unwrap();
    app.stop().unwrap();
    wait_for(&app, id, MeetingState::Done);

    let export = app.export(id, Format::Text, "날짜").unwrap();

    assert_eq!(export.file_name, "주간 회의.txt");
    assert_eq!(export.contents, "주간 회의\n날짜\n\n[00:00] 안녕하세요\n");
    assert!(app.export(id + 1, Format::Text, "날짜").is_err());
}

#[test]
fn transcribes_with_the_names_given_for_the_meeting() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Fake::default();
    let app = open(dir.path(), engine.clone(), microphone(false));

    let id = app
        .start("meeting", " 몰도바 \n\n동방정교, 몰도바\n")
        .unwrap();
    app.stop().unwrap();
    wait_for(&app, id, MeetingState::Done);

    assert_eq!(*engine.phrases.lock().unwrap(), ["몰도바", "동방정교"]);
}

#[test]
fn keeps_only_the_names_the_recognizer_reads() {
    let names: Vec<String> = (0..70).map(|n| format!("이름{n}")).collect();

    let kept = tiny_transcriber_lib::app::phrases(&names.join("\n"));

    assert_eq!(kept, names[..64]);
}
