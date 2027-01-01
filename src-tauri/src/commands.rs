//! What the window calls. Each command only passes on to `App`.
//! They are async so that none of them runs on the main thread.

use std::sync::Arc;

use tauri::State;

use crate::app::{App, Recording, Snapshot, Source};
use crate::capture::{AppNapGuard, CpalMicrophone, Recorder, SystemClock};
use crate::storage::Segment;

/// The real microphone.
pub fn microphone() -> Source {
    Arc::new(|writer| {
        let clock = SystemClock::new();
        let recorder = Recorder::start(writer, CpalMicrophone::new(clock), clock, AppNapGuard)?;
        Ok(Box::new(recorder) as Box<dyn Recording>)
    })
}

#[tauri::command(async)]
pub fn snapshot(app: State<'_, App>) -> Result<Snapshot, String> {
    app.snapshot()
}

#[tauri::command(async)]
pub fn start_recording(app: State<'_, App>, title: String) -> Result<i64, String> {
    app.start(&title)
}

#[tauri::command(async)]
pub fn stop_recording(app: State<'_, App>) -> Result<(), String> {
    app.stop()
}

#[tauri::command(async)]
pub fn transcript(app: State<'_, App>, id: i64) -> Result<Vec<Segment>, String> {
    app.transcript(id)
}

#[tauri::command(async)]
pub fn retry_transcription(app: State<'_, App>, id: i64) -> Result<(), String> {
    app.retry(id)
}
