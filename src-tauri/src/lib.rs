pub mod app;
pub mod capture;
pub mod storage;
pub mod timeline;
pub mod transcription;

pub fn run() {
    if let Err(error) = tauri::Builder::default().run(tauri::generate_context!()) {
        eprintln!("failed to start the app: {error}");
        std::process::exit(1);
    }
}
