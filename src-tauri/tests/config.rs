/// macOS ties microphone and audio capture permissions to the bundle identifier,
/// so changing it makes every user grant them again.
#[test]
fn bundle_identifier_is_stable() {
    let config: serde_json::Value =
        serde_json::from_str(include_str!("../tauri.conf.json")).expect("valid tauri.conf.json");

    assert_eq!(config["identifier"], "com.withgoru.tinytranscriber");
}
