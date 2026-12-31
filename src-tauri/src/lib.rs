pub mod storage;

pub fn run() {
    if let Err(error) = tauri::Builder::default().run(tauri::generate_context!()) {
        eprintln!("failed to start the app: {error}");
        std::process::exit(1);
    }
}
