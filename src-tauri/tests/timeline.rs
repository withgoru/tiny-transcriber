use std::convert::Infallible;
use std::f64::consts::TAU;

use tiny_transcriber_lib::timeline::{Aligner, Gap};

const OUT: usize = 16_000;

/// An aligner for a meeting that started at time 100, collecting what it writes.
struct Track {
    aligner: Aligner,
    channels: usize,
    out: Vec<i16>,
}

impl Track {
    fn new(rate: u32, channels: usize) -> Self {
        let aligner = Aligner::new(100.0, rate, channels);
        Self {
            aligner,
            channels,
            out: Vec::new(),
        }
    }

    fn push(&mut self, seconds: f64, mono: &[f32]) {
        let input: Vec<f32> = mono
            .iter()
            .flat_map(|&s| std::iter::repeat_n(s, self.channels))
            .collect();
        self.push_interleaved(seconds, &input);
    }

    fn push_interleaved(&mut self, seconds: f64, input: &[f32]) {
        let out = &mut self.out;
        self.aligner
            .push(100.0 + seconds, input, &mut |samples: &[i16]| {
                out.extend_from_slice(samples);
                Ok::<_, Infallible>(())
            })
            .unwrap();
    }

    fn finish(mut self) -> (Vec<i16>, Vec<Gap>) {
        let out = &mut self.out;
        self.aligner
            .finish(&mut |samples: &[i16]| {
                out.extend_from_slice(samples);
                Ok::<_, Infallible>(())
            })
            .unwrap();
        let gaps = self.aligner.gaps().to_vec();
        (self.out, gaps)
    }
}

fn tone(hz: f64, rate: u32, len: usize) -> Vec<f32> {
    (0..len)
        .map(|i| (0.5 * (TAU * hz * i as f64 / f64::from(rate)).sin()) as f32)
        .collect()
}

fn level(sample: i16) -> f64 {
    f64::from(sample) / 32768.0
}

/// The largest difference from a 440 Hz tone, away from the ends.
fn error_from_tone(out: &[i16]) -> f64 {
    let expected = tone(440.0, 16_000, out.len());
    (200..out.len() - 200)
        .map(|i| (level(out[i]) - f64::from(expected[i])).abs())
        .fold(0.0, f64::max)
}

#[test]
fn converts_48_khz_stereo_to_16_khz_mono() {
    let mut track = Track::new(48_000, 2);
    for (i, block) in tone(440.0, 48_000, 48_000).chunks(480).enumerate() {
        track.push(i as f64 * 0.01, block);
    }

    let (out, gaps) = track.finish();

    assert_eq!(out.len(), OUT);
    assert!(error_from_tone(&out) < 0.01, "{}", error_from_tone(&out));
    assert!(gaps.is_empty());
}

#[test]
fn averages_the_channels() {
    let mut track = Track::new(16_000, 2);
    track.push_interleaved(0.0, &[0.5, -0.25].repeat(1000));

    let (out, _) = track.finish();

    assert!((level(out[500]) - 0.125).abs() < 0.001, "{}", out[500]);
}

#[test]
fn removes_what_16_khz_cannot_hold() {
    let mut track = Track::new(48_000, 1);
    track.push(0.0, &tone(12_000.0, 48_000, 48_000));

    let (out, _) = track.finish();

    let loudest = out[200..out.len() - 200]
        .iter()
        .map(|s| s.unsigned_abs())
        .max();
    assert!(loudest.unwrap() < 200, "{loudest:?}");
}

#[test]
fn fills_a_gap_with_silence_and_records_where_it_was() {
    let mut track = Track::new(16_000, 1);
    track.push(0.0, &vec![0.5; OUT]);
    track.push(3.0, &vec![0.5; OUT]);

    let (out, gaps) = track.finish();

    assert_eq!(out.len(), 4 * OUT);
    assert!(out[OUT..3 * OUT].iter().all(|&s| s == 0));
    assert!(out[3 * OUT + 100] > 16_000);
    assert_eq!(
        gaps,
        [Gap {
            start: OUT as u64,
            len: 2 * OUT as u64
        }]
    );
}

#[test]
fn fills_the_start_of_a_late_track_with_silence() {
    let mut track = Track::new(16_000, 1);
    track.push(2.5, &vec![0.5; OUT]);

    let (out, gaps) = track.finish();

    assert_eq!(out.len(), 40_000 + OUT);
    assert!(out[..40_000].iter().all(|&s| s == 0));
    assert!(out[40_100] > 16_000);
    assert_eq!(
        gaps,
        [Gap {
            start: 0,
            len: 40_000
        }]
    );
}

#[test]
fn keeps_a_drifting_clock_on_the_timeline_for_an_hour() {
    // The device delivers 50 ppm more samples per second than it says it does.
    let real_rate = 16_000.0 * (1.0 + 50e-6);
    let mut track = Track::new(16_000, 1);
    let mut fed = 0;
    let mut block = vec![0.0; 1600];
    while (fed as f64) < 3601.0 * real_rate {
        let time = fed as f64 / real_rate;
        for (i, sample) in block.iter_mut().enumerate() {
            // A click exactly one hour into the meeting.
            let at = (fed + i) as f64 / real_rate - 3600.0;
            *sample = if (0.0..0.001).contains(&at) { 0.9 } else { 0.0 };
        }
        track.push(time, &block);
        fed += block.len();
    }

    let (out, gaps) = track.finish();

    let click = out.iter().position(|&s| s > 10_000).unwrap();
    let error = (click as f64 / 16_000.0 - 3600.0).abs();
    // Without correction the error would be 0.18 s.
    assert!(error < 0.01, "{error}");
    assert!(gaps.is_empty());
}

#[test]
fn does_not_take_timestamp_jitter_for_a_gap() {
    let mut track = Track::new(16_000, 1);
    for i in 0..1000 {
        let jitter = if i % 2 == 0 { 0.005 } else { -0.005 };
        track.push(f64::from(i) * 0.01 + jitter, &tone(440.0, 16_000, 160));
    }

    let (out, gaps) = track.finish();

    assert!(gaps.is_empty(), "{gaps:?}");
    assert!(out.len().abs_diff(10 * OUT) < 200, "{}", out.len());
}

#[test]
fn drops_audio_for_a_time_that_is_already_written() {
    let mut track = Track::new(16_000, 1);
    track.push(0.0, &vec![0.5; 2 * OUT]);
    // A restarted stream repeats the second half.
    track.push(1.0, &vec![-0.5; 2 * OUT]);

    let (out, _) = track.finish();

    assert_eq!(out.len(), 3 * OUT);
    assert!(out[OUT + OUT / 2] > 16_000);
    assert!(out[2 * OUT + 100] < -16_000);
}

#[test]
fn ignores_an_impossible_timestamp() {
    let mut track = Track::new(16_000, 1);
    track.push(0.0, &vec![0.5; OUT]);
    track.push(f64::NAN, &vec![0.5; OUT]);
    track.push(1e12, &vec![0.5; OUT]);

    let (out, gaps) = track.finish();

    assert_eq!(out.len(), 3 * OUT);
    assert!(gaps.is_empty());
}

#[test]
fn keeps_the_audio_after_a_first_timestamp_from_long_ago() {
    let mut track = Track::new(16_000, 1);
    // A device that reports zero on a clock that has run for days.
    track.push(-200_000.0, &vec![0.5; OUT]);
    track.push(1.0, &vec![0.5; OUT]);

    let (out, _) = track.finish();

    assert_eq!(out.len(), 2 * OUT);
    assert!(out[OUT + 100] > 16_000);
}

#[test]
fn keeps_the_audio_after_a_timestamp_from_long_ago_in_mid_recording() {
    let mut track = Track::new(16_000, 1);
    track.push(0.0, &vec![0.5; OUT]);
    track.push(-200_000.0, &vec![0.5; OUT]);
    track.push(2.0, &vec![0.5; OUT]);

    let (out, gaps) = track.finish();

    assert_eq!(out.len(), 3 * OUT);
    assert!(out[2 * OUT + 100] > 16_000);
    assert!(gaps.is_empty());
}

#[test]
fn does_not_let_repeated_small_losses_add_up() {
    let mut track = Track::new(16_000, 1);
    // Ten minutes in which every tenth block of 10 ms is lost.
    for i in (0..60_000).filter(|i| i % 10 != 9) {
        track.push(f64::from(i) * 0.01, &[0.5; 160]);
    }

    let (out, gaps) = track.finish();

    assert!(out.len().abs_diff(600 * OUT) < OUT / 5, "{}", out.len());
    assert!(!gaps.is_empty());
}

#[test]
fn does_not_fill_an_impossibly_long_ending() {
    let mut track = Track::new(16_000, 1);
    track.push(0.0, &vec![0.5; OUT]);
    let out = &mut track.out;
    track
        .aligner
        .end_at(100.0 + 25.0 * 3600.0, &mut |samples: &[i16]| {
            out.extend_from_slice(samples);
            Ok::<_, Infallible>(())
        })
        .unwrap();

    assert_eq!(track.out.len(), OUT);
}
