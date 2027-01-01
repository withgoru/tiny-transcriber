use std::cell::RefCell;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::rc::Rc;

use tiny_transcriber_lib::storage::{
    CHUNK_SAMPLES, ChunkFile, ChunkFiles, MeetingState, MeetingStore, Mode, StorageError,
    TrackWriter, read_chunks, resume_unfinished,
};

fn ramp(len: usize) -> Vec<i16> {
    (0..len).map(|i| (i % 30_000) as i16).collect()
}

fn read_all(dir: &Path) -> Vec<i16> {
    read_chunks(dir)
        .expect("list chunks")
        .flat_map(|chunk| chunk.expect("read chunk").samples)
        .collect()
}

#[test]
fn keeps_every_sample_across_chunk_boundaries() {
    let dir = tempfile::tempdir().unwrap();
    let samples = ramp(CHUNK_SAMPLES * 2 + 123);
    let mut writer = TrackWriter::create(dir.path()).unwrap();

    for block in samples.chunks(7_001) {
        writer.append(block).unwrap();
    }
    writer.sync().unwrap();

    assert_eq!(read_all(dir.path()), samples);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 3);
}

#[test]
fn never_overwrites_audio_that_is_already_stored() {
    let dir = tempfile::tempdir().unwrap();
    TrackWriter::create(dir.path())
        .unwrap()
        .append(&[1, 2])
        .unwrap();

    let result = TrackWriter::create(dir.path()).unwrap().append(&[9]);

    assert!(matches!(result, Err(StorageError::Io(_))));
    assert_eq!(read_all(dir.path()), [1, 2]);
}

#[test]
fn recovers_a_chunk_cut_in_the_middle_of_a_sample() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("000000.pcm"), [1, 0, 2, 0, 3]).unwrap();

    assert_eq!(read_all(dir.path()), [1, 2]);
}

#[test]
fn fills_a_short_or_missing_chunk_with_silence_to_keep_later_times() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("000000.pcm"), [5, 0]).unwrap();
    fs::write(dir.path().join("000002.pcm"), [7, 0]).unwrap();

    let chunks: Vec<_> = read_chunks(dir.path())
        .unwrap()
        .map(Result::unwrap)
        .collect();

    let lengths: Vec<_> = chunks.iter().map(|c| (c.samples.len(), c.padded)).collect();
    assert_eq!(
        lengths,
        [
            (CHUNK_SAMPLES, CHUNK_SAMPLES - 1),
            (CHUNK_SAMPLES, CHUNK_SAMPLES),
            (1, 0)
        ]
    );
    assert_eq!(chunks[2].samples, [7]);
}

#[test]
fn a_track_without_audio_is_empty() {
    let dir = tempfile::tempdir().unwrap();

    assert_eq!(read_all(&dir.path().join("system")), Vec::<i16>::new());
}

/// Accepts `room` bytes, then reports a full disk.
struct SmallDisk {
    room: Rc<RefCell<usize>>,
}

impl Write for SmallDisk {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let mut room = self.room.borrow_mut();
        if *room == 0 {
            return Err(io::ErrorKind::StorageFull.into());
        }
        let written = data.len().min(*room);
        *room -= written;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl ChunkFile for SmallDisk {
    fn sync(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl ChunkFiles for SmallDisk {
    fn create(&mut self, _index: usize) -> io::Result<Box<dyn ChunkFile>> {
        Ok(Box::new(SmallDisk {
            room: self.room.clone(),
        }))
    }
}

#[test]
fn reports_a_full_disk() {
    let room = Rc::new(RefCell::new(3));
    let mut writer = TrackWriter::with_files(SmallDisk { room: room.clone() });

    let result = writer.append(&[1, 2, 3]);

    assert!(matches!(result, Err(StorageError::DiskFull)));
    // Half a sample may be on disk, so writing on would shift everything after it.
    *room.borrow_mut() = 100;
    assert!(matches!(writer.append(&[4]), Err(StorageError::DiskFull)));
    assert_eq!(*room.borrow(), 100);
}

fn state_of(store: &MeetingStore, id: i64) -> MeetingState {
    store.meeting(id).unwrap().state
}

#[test]
fn finds_unfinished_meetings_after_a_restart_and_transcribes_them() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("meetings.db");
    let (crashed, interrupted, finished) = {
        let store = MeetingStore::open(&path).unwrap();
        let crashed = store.create("crashed", Mode::Online).unwrap();
        let interrupted = store.create("interrupted", Mode::InPerson).unwrap();
        store.finish_recording(interrupted).unwrap();
        let finished = store.create("finished", Mode::InPerson).unwrap();
        store.finish_recording(finished).unwrap();
        store.mark_done(finished).unwrap();
        (crashed, interrupted, finished)
    };

    let store = MeetingStore::open(&path).unwrap();
    let mut transcribed = Vec::new();
    resume_unfinished(&store, |meeting| {
        transcribed.push(meeting.id);
        Ok(())
    })
    .unwrap();

    assert_eq!(transcribed, [crashed, interrupted]);
    for id in [crashed, interrupted, finished] {
        assert_eq!(state_of(&store, id), MeetingState::Done);
    }
}

#[test]
fn stores_a_failed_transcription_and_allows_a_retry() {
    let dir = tempfile::tempdir().unwrap();
    let store = MeetingStore::open(&dir.path().join("meetings.db")).unwrap();
    let first = store.create("first", Mode::InPerson).unwrap();
    let second = store.create("second", Mode::InPerson).unwrap();

    resume_unfinished(&store, |meeting| {
        if meeting.id == first {
            Err("model file: cannot read".to_owned())
        } else {
            Ok(())
        }
    })
    .unwrap();

    let failed = store.meeting(first).unwrap();
    assert_eq!(failed.state, MeetingState::Failed);
    assert_eq!(failed.error.as_deref(), Some("model file: cannot read"));
    assert_eq!(state_of(&store, second), MeetingState::Done);

    store.retry(first).unwrap();

    let retried = store.meeting(first).unwrap();
    assert_eq!(retried.state, MeetingState::Transcribing);
    assert_eq!(retried.error, None);
}

#[test]
fn rejects_a_state_change_that_skips_a_step() {
    let dir = tempfile::tempdir().unwrap();
    let store = MeetingStore::open(&dir.path().join("meetings.db")).unwrap();
    let id = store.create("meeting", Mode::Online).unwrap();

    let result = store.mark_done(id);

    assert!(matches!(result, Err(StorageError::WrongState { .. })));
    assert_eq!(state_of(&store, id), MeetingState::Recording);
}

#[test]
fn ignores_a_file_that_is_not_named_like_a_chunk() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("000000.pcm"), [1, 0]).unwrap();
    fs::write(dir.path().join("99999999.pcm"), [2, 0]).unwrap();
    fs::write(dir.path().join("7.pcm"), [3, 0]).unwrap();

    assert_eq!(read_all(dir.path()), [1]);
}

#[test]
fn keeps_the_phrases_of_a_meeting() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("meetings.db");
    let store = MeetingStore::open(&path).unwrap();
    let id = store.create("meeting", Mode::InPerson).unwrap();
    assert!(store.phrases(id).unwrap().is_empty());

    store
        .set_phrases(id, &["몰도바".to_owned(), "a b".to_owned()])
        .unwrap();
    drop(store);

    let store = MeetingStore::open(&path).unwrap();
    assert_eq!(store.phrases(id).unwrap(), ["몰도바", "a b"]);
}
