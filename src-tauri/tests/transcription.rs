use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tiny_transcriber_lib::storage::{
    MeetingStore, Mode, Segment, StorageError, Track, TrackWriter,
};
use tiny_transcriber_lib::transcription::{Engine, Recognizer, TinyAsr, transcribe_meeting};

const RATE: usize = 16_000;

/// One segment per second of audio, named after the value of its first sample.
#[derive(Default)]
struct PerSecond {
    audio: Vec<f32>,
    given: usize,
}

impl Recognizer for PerSecond {
    fn push(&mut self, pcm: &[f32]) {
        self.audio.extend_from_slice(pcm);
    }

    fn finish(&mut self) {}

    fn next_segment(&mut self) -> Option<(f64, f64, String)> {
        let start = self.given * RATE;
        let sample = (self.audio.get(start + RATE - 1).and(self.audio.get(start)))?;
        let text = format!("v{}", (sample * 32768.0) as i16);
        let second = self.given as f64;
        self.given += 1;
        Some((second, second + 1.0, text))
    }
}

#[derive(Clone, Copy)]
struct Fake;

impl Engine for Fake {
    type Model = ();

    fn load(&self) -> Result<(), String> {
        Ok(())
    }

    fn recognizer<'m>(&self, _: &'m (), _: &[String]) -> Result<Box<dyn Recognizer + 'm>, String> {
        Ok(Box::new(PerSecond::default()))
    }
}

struct Panics;

impl Engine for Panics {
    type Model = ();

    fn load(&self) -> Result<(), String> {
        panic!("broken engine");
    }

    fn recognizer<'m>(&self, _: &'m (), _: &[String]) -> Result<Box<dyn Recognizer + 'm>, String> {
        unreachable!()
    }
}

struct Meeting {
    dir: tempfile::TempDir,
    store: MeetingStore,
    id: i64,
}

impl Meeting {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = MeetingStore::open(&dir.path().join("meetings.db")).unwrap();
        let id = store.create("meeting", Mode::Online).unwrap();
        store.finish_recording(id).unwrap();
        Self { dir, store, id }
    }

    fn audio(&self) -> PathBuf {
        self.dir.path().join("audio")
    }

    fn record(&self, track: Track, samples: &[i16]) {
        let mut writer = TrackWriter::create(&self.audio().join(track.dir_name())).unwrap();
        writer.append(samples).unwrap();
    }

    fn transcribe(&self, engine: impl Engine) -> Result<Vec<f32>, String> {
        let mut progress = Vec::new();
        transcribe_meeting(&self.store, self.id, &self.audio(), engine, |p| {
            progress.push(p)
        })?;
        Ok(progress)
    }

    fn segments(&self) -> Vec<(Track, f64, String)> {
        let segments = self.store.segments(self.id).unwrap();
        segments
            .into_iter()
            .map(|s| (s.track, s.start, s.text))
            .collect()
    }
}

fn seconds(values: &[i16]) -> Vec<i16> {
    values.iter().flat_map(|&v| [v; RATE]).collect()
}

#[test]
fn merges_the_segments_of_two_tracks_in_time_order() {
    let meeting = Meeting::new();
    meeting.record(Track::Mic, &seconds(&[1, 2]));
    meeting.record(Track::System, &seconds(&[3, 4]));

    meeting.transcribe(Fake).unwrap();

    let order: Vec<_> = meeting.segments().into_iter().map(|s| (s.1, s.2)).collect();
    let expected = [(0.0, "v1"), (0.0, "v3"), (1.0, "v2"), (1.0, "v4")];
    assert_eq!(order, expected.map(|(t, v)| (t, v.to_owned())));
}

#[test]
fn reports_progress_rising_from_zero_to_one() {
    let meeting = Meeting::new();
    meeting.record(Track::Mic, &vec![1; 70 * RATE]);

    let progress = meeting.transcribe(Fake).unwrap();

    assert_eq!(progress.first(), Some(&0.0));
    assert_eq!(progress.last(), Some(&1.0));
    assert!(progress.is_sorted());
    assert!(progress.len() > 3);
}

#[test]
fn does_not_store_a_segment_twice_when_it_resumes() {
    let meeting = Meeting::new();
    meeting.record(Track::Mic, &seconds(&[1, 2, 3]));
    let first = Segment {
        track: Track::Mic,
        start: 0.0,
        end: 1.0,
        text: "v1".to_owned(),
    };
    meeting.store.add_segment(meeting.id, &first).unwrap();

    meeting.transcribe(Fake).unwrap();
    meeting.transcribe(Fake).unwrap();

    let texts: Vec<_> = meeting.segments().into_iter().map(|s| s.2).collect();
    assert_eq!(texts, ["v1", "v2", "v3"]);
}

#[test]
fn keeps_a_panic_inside_the_transcription_thread() {
    let meeting = Meeting::new();
    meeting.record(Track::Mic, &seconds(&[1]));

    let error = meeting.transcribe(Panics).unwrap_err();

    assert!(error.contains("broken engine"), "{error}");
}

fn models() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../models")
}

#[test]
fn reports_missing_and_damaged_models() {
    let meeting = Meeting::new();
    meeting.record(Track::Mic, &seconds(&[1]));
    let damaged = meeting.dir.path().join("damaged.tzf");
    std::fs::write(&damaged, b"not a model").unwrap();

    for asr in [meeting.dir.path().join("missing.tzf"), damaged] {
        let engine = TinyAsr::new(asr, models().join("silero_vad.onnx"));

        assert!(meeting.transcribe(engine).is_err());
    }
}

#[test]
fn reports_an_unreadable_chunk_as_an_error() {
    let meeting = Meeting::new();
    meeting.record(Track::Mic, &seconds(&[1]));
    // A directory where the chunk should be cannot be read.
    let chunk = meeting.audio().join("mic/000001.pcm");
    std::fs::create_dir(chunk).unwrap();

    assert!(meeting.transcribe(Fake).is_err());
}

#[test]
fn reports_a_meeting_without_any_audio_as_an_error() {
    let meeting = Meeting::new();

    let error = meeting.transcribe(Fake).unwrap_err();

    assert!(error.contains("no recorded audio"), "{error}");
}

/// Needs the files from `pnpm models`.
#[test]
fn transcribes_korean_speech() {
    let meeting = Meeting::new();
    let mut samples = Vec::new();
    for file in ["moldova.pcm", "spain.pcm"] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/audio")
            .join(file);
        let bytes = std::fs::read(path).unwrap();
        samples.extend(
            bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| i16::from_le_bytes(*p)),
        );
        samples.extend([0; 4 * RATE]);
    }
    meeting.record(Track::Mic, &samples);
    let engine = TinyAsr::new(models().join("ko.tzf"), models().join("silero_vad.onnx"));

    meeting.transcribe(engine).unwrap();

    let segments = meeting.segments();
    assert_eq!(segments.len(), 2, "{segments:?}");
    assert!(segments[0].2.contains("몰도바"), "{segments:?}");
    assert!(segments[1].2.contains("스페인"), "{segments:?}");
    assert!(segments[1].1 > 9.0, "{segments:?}");
}

#[test]
fn does_not_open_a_database_from_a_newer_app() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("meetings.db");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.pragma_update(None, "user_version", 99).unwrap();

    let result = MeetingStore::open(&path);

    assert!(matches!(result, Err(StorageError::NewerDatabase)));
    let version: i64 = db
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, 99);
}

#[test]
fn upgrades_a_database_without_segments() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("meetings.db");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(
        "CREATE TABLE meetings (id INTEGER PRIMARY KEY AUTOINCREMENT, title TEXT NOT NULL,
            mode TEXT NOT NULL, state TEXT NOT NULL, error TEXT,
            created_at INTEGER NOT NULL DEFAULT (unixepoch()));
         INSERT INTO meetings (title, mode, state) VALUES ('old', 'online', 'done');
         PRAGMA user_version = 1;",
    )
    .unwrap();

    let store = MeetingStore::open(&path).unwrap();

    assert_eq!(store.meeting(1).unwrap().title, "old");
    assert!(store.segments(1).unwrap().is_empty());
}

/// Remembers the phrases each recognizer was made with.
#[derive(Clone, Default)]
struct Remembers(Arc<Mutex<Vec<Vec<String>>>>);

impl Engine for Remembers {
    type Model = ();

    fn load(&self) -> Result<(), String> {
        Ok(())
    }

    fn recognizer<'m>(
        &self,
        _: &'m (),
        phrases: &[String],
    ) -> Result<Box<dyn Recognizer + 'm>, String> {
        self.0.lock().unwrap().push(phrases.to_vec());
        Ok(Box::new(PerSecond::default()))
    }
}

#[test]
fn gives_the_phrases_of_the_meeting_to_the_recognizer() {
    let dir = tempfile::tempdir().unwrap();
    let store = MeetingStore::open(&dir.path().join("meetings.db")).unwrap();
    let id = store.create("meeting", Mode::InPerson).unwrap();
    let phrases = vec!["몰도바".to_owned(), "동방정교".to_owned()];
    store.set_phrases(id, &phrases).unwrap();
    let track = dir.path().join(Track::Mic.dir_name());
    TrackWriter::create(&track)
        .unwrap()
        .append(&[1; RATE])
        .unwrap();
    let engine = Remembers::default();

    transcribe_meeting(&store, id, dir.path(), engine.clone(), |_| {}).unwrap();

    assert_eq!(*engine.0.lock().unwrap(), [phrases]);
}
