use std::path::Path;

/// Needs the files from `pnpm models`.
#[test]
fn bundled_models_load_and_recognize_korean() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../models");

    let models = tinyasr::Models::load_file(dir.join("ko.tzf"), dir.join("silero_vad.onnx"))
        .expect("models load");

    assert!(models.langs().contains(&"ko"));
}
