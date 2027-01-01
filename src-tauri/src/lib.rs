pub mod app;
pub mod capture;
mod commands;
pub mod export;
pub mod storage;
pub mod timeline;
pub mod transcription;

use tauri::path::BaseDirectory;
use tauri::{Manager, RunEvent};

use app::App;
use transcription::TinyAsr;

pub fn run() {
    let built = tauri::Builder::default()
        // First, so that a second run ends before it touches the data: it would take
        // the meeting being recorded for one that was cut off.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(window) = app.get_webview_window("main") {
                // Nothing to do if the window cannot be raised.
                let _ = window.set_focus();
            }
        }))
        // Only Rust opens dialogs, so the window gets no permission for them.
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            commands::snapshot,
            commands::start_recording,
            commands::stop_recording,
            commands::transcript,
            commands::retry_transcription,
            commands::export_transcript,
        ])
        .setup(|app| {
            let model = |name: &str| {
                app.path()
                    .resolve(format!("models/{name}"), BaseDirectory::Resource)
            };
            // `TinyAsr` is cheap to copy around: it loads the files for each meeting.
            let engine = TinyAsr::new(model("ko.tzf")?, model("silero_vad.onnx")?);
            let data = app.path().app_data_dir()?;
            app.manage(App::open(&data, engine, commands::microphone())?);
            Ok(())
        })
        .build(tauri::generate_context!());
    match built {
        Ok(built) => built.run(|handle, event| {
            // Quitting ends the recording properly.
            if let RunEvent::Exit = event
                && let Some(app) = handle.try_state::<App>()
                && let Err(error) = app.stop()
            {
                eprintln!("failed to end the recording: {error}");
            }
        }),
        Err(error) => {
            eprintln!("failed to start the app: {error}");
            std::process::exit(1);
        }
    }
}
