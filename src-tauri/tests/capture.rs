use std::any::Any;
use std::cell::{Cell, RefCell};
use std::io::{self, Write};
use std::path::Path;
use std::rc::Rc;

use tiny_transcriber_lib::capture::{
    BlockSink, CaptureError, Clock, KeepAwake, Microphone, Opened, Recorder,
};
use tiny_transcriber_lib::storage::{
    ChunkFile, ChunkFiles, StorageError, TrackWriter, read_chunks,
};
use tiny_transcriber_lib::timeline::Gap;

const RATE: usize = 16_000;

#[derive(Default)]
struct Devices {
    /// The default input as (name, sample rate).
    default: Option<(&'static str, u32)>,
    sink: Option<BlockSink>,
    opened: usize,
    open_streams: usize,
    awake: f64,
    asleep: f64,
    held: usize,
}

#[derive(Clone)]
struct Fake(Rc<RefCell<Devices>>);

impl Fake {
    fn new() -> Self {
        let fake = Self(Rc::default());
        fake.0.borrow_mut().default = Some(("built-in", RATE as u32));
        fake
    }

    /// One second passes and the device delivers it.
    fn deliver(&self, value: f32) {
        let mut devices = self.0.borrow_mut();
        let rate = devices.default.expect("a device").1 as usize;
        let time = devices.awake;
        devices
            .sink
            .as_mut()
            .unwrap()
            .push(time, &vec![value; rate]);
        devices.awake += 1.0;
    }

    fn pass(&self, seconds: f64) {
        self.0.borrow_mut().awake += seconds;
    }

    fn sleep(&self, seconds: f64) {
        self.0.borrow_mut().asleep += seconds;
    }

    fn recorder(&self, dir: &Path) -> Recorder<Fake, Fake> {
        let writer = TrackWriter::create(dir).unwrap();
        Recorder::start(writer, self.clone(), self.clone(), self.clone()).unwrap()
    }
}

struct Stream(Rc<RefCell<Devices>>);

impl Drop for Stream {
    fn drop(&mut self) {
        self.0.borrow_mut().open_streams -= 1;
    }
}

impl Microphone for Fake {
    fn default_device(&mut self) -> Option<String> {
        self.0.borrow().default.map(|(name, _)| name.to_owned())
    }

    fn open(&mut self, sink: BlockSink) -> Result<Opened, CaptureError> {
        let mut devices = self.0.borrow_mut();
        let (name, rate) = devices.default.ok_or(CaptureError::NoMicrophone)?;
        devices.sink = Some(sink);
        devices.opened += 1;
        devices.open_streams += 1;
        Ok(Opened {
            device: name.to_owned(),
            rate,
            channels: 1,
            stream: Box::new(Stream(self.0.clone())),
        })
    }
}

impl Clock for Fake {
    fn awake(&self) -> f64 {
        self.0.borrow().awake
    }

    fn total(&self) -> f64 {
        let devices = self.0.borrow();
        devices.awake + devices.asleep
    }
}

struct Hold(Rc<RefCell<Devices>>);

impl Drop for Hold {
    fn drop(&mut self) {
        self.0.borrow_mut().held -= 1;
    }
}

impl KeepAwake for Fake {
    fn hold(&self) -> Box<dyn Any> {
        self.0.borrow_mut().held += 1;
        Box::new(Hold(self.0.clone()))
    }
}

fn samples(dir: &Path) -> Vec<i16> {
    read_chunks(dir)
        .unwrap()
        .flat_map(|chunk| chunk.unwrap().samples)
        .collect()
}

/// The value in the middle of each second.
fn seconds(dir: &Path) -> Vec<i16> {
    samples(dir)
        .chunks(RATE)
        .map(|second| (second[second.len() / 2] + 50) / 100 * 100)
        .collect()
}

const LOUD: f32 = 10_000.0 / 32_768.0;

#[test]
fn records_from_start_to_stop_and_keeps_the_mac_awake_meanwhile() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::new();
    let mut recorder = fake.recorder(dir.path());
    assert_eq!(fake.0.borrow().held, 1);

    fake.deliver(LOUD);
    recorder.poll().unwrap();
    fake.deliver(LOUD);
    let report = recorder.stop().unwrap();

    assert_eq!(samples(dir.path()).len(), 2 * RATE);
    assert_eq!(seconds(dir.path()), [10_000, 10_000]);
    assert!(report.gaps.is_empty());
    assert_eq!(report.overflows, 0);
    assert_eq!(fake.0.borrow().held, 0);
    assert_eq!(fake.0.borrow().open_streams, 0);
}

#[test]
fn does_not_start_without_a_microphone() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::new();
    fake.0.borrow_mut().default = None;

    let writer = TrackWriter::create(dir.path()).unwrap();
    let result = Recorder::start(writer, fake.clone(), fake.clone(), fake.clone());

    assert!(matches!(result, Err(CaptureError::NoMicrophone)));
    assert_eq!(fake.0.borrow().held, 0);
}

#[test]
fn follows_the_default_device_to_one_with_another_rate() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::new();
    let mut recorder = fake.recorder(dir.path());
    fake.deliver(LOUD);

    fake.0.borrow_mut().default = Some(("headset", 48_000));
    fake.pass(2.0);
    recorder.poll().unwrap();
    fake.deliver(LOUD);
    let report = recorder.stop().unwrap();

    assert_eq!(fake.0.borrow().opened, 2);
    assert_eq!(seconds(dir.path()), [10_000, 0, 0, 10_000]);
    assert_eq!(
        report.gaps,
        [Gap {
            start: RATE as u64,
            len: 2 * RATE as u64
        }]
    );
}

#[test]
fn reopens_a_stream_that_failed_as_soon_as_a_device_is_there() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::new();
    let mut recorder = fake.recorder(dir.path());
    fake.deliver(LOUD);

    fake.0.borrow_mut().sink.as_mut().unwrap().fail();
    fake.0.borrow_mut().default = None;
    let status = recorder.poll().unwrap();
    assert!(!status.recording);

    fake.pass(3.0);
    fake.0.borrow_mut().default = Some(("built-in", RATE as u32));
    let status = recorder.poll().unwrap();
    assert!(status.recording);
    fake.deliver(LOUD);
    recorder.stop().unwrap();

    assert_eq!(seconds(dir.path()), [10_000, 0, 0, 0, 10_000]);
}

#[test]
fn records_the_sleep_as_a_gap_and_reopens_the_stream_after_waking() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::new();
    let mut recorder = fake.recorder(dir.path());
    fake.deliver(LOUD);
    recorder.poll().unwrap();

    fake.sleep(3.0);
    recorder.poll().unwrap();
    fake.deliver(LOUD);
    recorder.poll().unwrap();
    let report = recorder.stop().unwrap();

    assert_eq!(fake.0.borrow().opened, 2);
    assert_eq!(seconds(dir.path()), [10_000, 0, 0, 0, 10_000]);
    assert_eq!(report.gaps.len(), 1);
}

#[test]
fn counts_the_blocks_lost_when_the_buffer_is_full() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::new();
    let recorder = fake.recorder(dir.path());

    // Far more than the buffer holds, without a poll in between.
    for _ in 0..200 {
        fake.deliver(LOUD);
    }
    let report = recorder.stop().unwrap();

    assert!(report.overflows > 0);
    // What was lost is silence at the end, and recorded as missing.
    assert_eq!(samples(dir.path()).len(), 200 * RATE);
    assert!(samples(dir.path())[199 * RATE..].iter().all(|&s| s == 0));
    assert_eq!(report.gaps.len(), 1);
}

/// A disk with room for nothing.
struct NoRoom;

impl Write for NoRoom {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::ErrorKind::StorageFull.into())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl ChunkFile for NoRoom {
    fn sync(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl ChunkFiles for NoRoom {
    fn create(&mut self, _: usize) -> io::Result<Box<dyn ChunkFile>> {
        Ok(Box::new(NoRoom))
    }
}

#[test]
fn reports_that_the_disk_is_full() {
    let fake = Fake::new();
    let writer = TrackWriter::with_files(NoRoom);
    let mut recorder = Recorder::start(writer, fake.clone(), fake.clone(), fake.clone()).unwrap();

    fake.deliver(LOUD);
    let result = recorder.poll();

    assert!(matches!(
        result,
        Err(CaptureError::Storage(StorageError::DiskFull))
    ));
}

#[test]
fn syncs_the_audio_to_the_disk_while_recording() {
    let fake = Fake::new();
    let syncs = Rc::new(Cell::new(0));
    let writer = TrackWriter::with_files(Counting(syncs.clone()));
    let mut recorder = Recorder::start(writer, fake.clone(), fake.clone(), fake.clone()).unwrap();

    for _ in 0..12 {
        fake.deliver(LOUD);
        recorder.poll().unwrap();
    }

    assert_eq!(syncs.get(), 2);
}

#[derive(Clone)]
struct Counting(Rc<Cell<usize>>);

impl Write for Counting {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl ChunkFile for Counting {
    fn sync(&mut self) -> io::Result<()> {
        self.0.set(self.0.get() + 1);
        Ok(())
    }
}

impl ChunkFiles for Counting {
    fn create(&mut self, _: usize) -> io::Result<Box<dyn ChunkFile>> {
        Ok(Box::new(self.clone()))
    }
}

#[test]
fn reopens_a_stream_that_went_quiet_without_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::new();
    let mut recorder = fake.recorder(dir.path());
    fake.deliver(LOUD);
    recorder.poll().unwrap();

    fake.pass(4.0);
    assert!(recorder.poll().unwrap().recording);
    assert_eq!(fake.0.borrow().opened, 1);

    fake.pass(2.0);
    let status = recorder.poll().unwrap();
    assert_eq!(fake.0.borrow().opened, 2);
    assert!(!status.recording);
    assert!(status.problem.is_some());

    fake.deliver(LOUD);
    let status = recorder.poll().unwrap();
    assert!(status.recording);
    assert!(status.problem.is_none());
    let report = recorder.stop().unwrap();

    assert_eq!(seconds(dir.path()), [10_000, 0, 0, 0, 0, 0, 0, 10_000]);
    assert_eq!(report.gaps.len(), 1);
}

#[test]
fn records_the_audio_missing_at_the_end() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::new();
    let mut recorder = fake.recorder(dir.path());
    fake.deliver(LOUD);
    fake.0.borrow_mut().sink.as_mut().unwrap().fail();
    fake.0.borrow_mut().default = None;
    recorder.poll().unwrap();

    fake.pass(2.0);
    // The computer also slept since the last poll.
    fake.sleep(3.0);
    let report = recorder.stop().unwrap();

    assert_eq!(samples(dir.path()).len(), 6 * RATE);
    assert_eq!(
        report.gaps,
        [Gap {
            start: RATE as u64,
            len: 5 * RATE as u64
        }]
    );
}

#[test]
fn does_not_claim_to_record_while_the_stream_keeps_failing() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::new();
    let mut recorder = fake.recorder(dir.path());
    let mut fail_and_poll = || {
        fake.0.borrow_mut().sink.as_mut().unwrap().fail();
        fake.pass(0.1);
        recorder.poll().unwrap()
    };

    fail_and_poll();
    let status = fail_and_poll();

    assert!(!status.recording);
    assert!(status.problem.is_some());
    fake.deliver(LOUD);
    assert!(recorder.poll().unwrap().recording);
}

#[test]
fn waits_longer_each_time_for_a_stream_that_is_slow_to_start() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::new();
    let mut recorder = fake.recorder(dir.path());

    fake.pass(6.0);
    recorder.poll().unwrap();
    assert_eq!(fake.0.borrow().opened, 2);
    fake.pass(6.0);
    recorder.poll().unwrap();
    assert_eq!(fake.0.borrow().opened, 2);
    fake.pass(5.0);
    recorder.poll().unwrap();
    assert_eq!(fake.0.borrow().opened, 3);
}

#[test]
fn reports_how_loud_the_microphone_is() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::new();
    let mut recorder = fake.recorder(dir.path());

    fake.deliver(LOUD);
    let loud = recorder.poll().unwrap().level;
    fake.deliver(0.0);
    let quiet = recorder.poll().unwrap().level;

    assert!((loud - LOUD).abs() < 0.001, "{loud}");
    assert_eq!(quiet, 0.0);
}
