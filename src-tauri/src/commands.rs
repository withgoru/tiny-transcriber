//! What the window calls. Each command only passes on to `App`.
//! They are async so that none of them runs on the main thread.

use std::fs;
use std::sync::Arc;

use tauri::{State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

use crate::app::{App, Recording, Snapshot, Source};
use crate::capture::{AppNapGuard, CpalMicrophone, Recorder, SystemClock};
use crate::export::Format;
use crate::storage::{Segment, StorageError};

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
pub fn start_recording(app: State<'_, App>, title: String, names: String) -> Result<i64, String> {
    app.start(&title, &names)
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

/// Saves the transcript where the user says. `false` if they chose nowhere.
#[tauri::command(async)]
pub fn export_transcript(
    window: WebviewWindow,
    app: State<'_, App>,
    id: i64,
    format: Format,
    date: String,
) -> Result<bool, String> {
    let export = app.export(id, format, &date)?;
    let chosen = window
        .dialog()
        .file()
        .set_parent(&window)
        .set_file_name(&export.file_name)
        .blocking_save_file();
    let Some(chosen) = chosen else {
        return Ok(false);
    };
    let path = chosen.into_path().map_err(|error| error.to_string())?;
    fs::write(path, export.contents).map_err(|error| StorageError::from(error).to_string())?;
    Ok(true)
}
