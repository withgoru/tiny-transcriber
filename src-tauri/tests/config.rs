/// macOS ties microphone and audio capture permissions to the bundle identifier,
/// so changing it makes every user grant them again.
#[test]
fn bundle_identifier_is_stable() {
    let config: serde_json::Value =
        serde_json::from_str(include_str!("../tauri.conf.json")).expect("valid tauri.conf.json");

    assert_eq!(config["identifier"], "com.withgoru.tinytranscriber");
}

#[test]
fn asks_for_the_microphone() {
    let info = include_str!("../Info.plist");
    let entitlements = include_str!("../Entitlements.plist");
    let config: serde_json::Value =
        serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();

    assert!(info.contains("<key>NSMicrophoneUsageDescription</key>"));
    assert!(entitlements.contains("<key>com.apple.security.device.audio-input</key>"));
    assert_eq!(
        config["bundle"]["macOS"]["entitlements"],
        "Entitlements.plist"
    );
}

#[test]
fn ships_the_models_the_app_loads() {
    let config: serde_json::Value =
        serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
    let resources = &config["bundle"]["resources"];

    assert_eq!(resources["../models/ko.tzf"], "models/ko.tzf");
    assert_eq!(
        resources["../models/silero_vad.onnx"],
        "models/silero_vad.onnx"
    );
}
