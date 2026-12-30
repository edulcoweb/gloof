//! Writes `crates/loof-settings-model/tests/fixtures/registry.json`:
//! the real compiled registry, serialized exactly as
//! `SettingsState::snapshot()` sends it to Settings, so the Settings model tests exercise the
//! engine against the actual graph instead of a hand-written stand-in. Regenerate after any
//! `registry/*.toml` change with:
//!
//! ```sh
//! cargo run -p loof-registry --features json --example registry_fixture
//! ```
//!
//! `registry_json_fixture_is_up_to_date` (`tests/registry_tests.rs`) fails the build when this
//! file drifts from the compiled registry.

fn main() {
    let json = loof_registry::Registry.to_json();
    let text = serde_json::to_string_pretty(&json).expect("serialize registry to JSON");

    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let out_path = manifest_dir.join("../loof-settings-model/tests/fixtures/registry.json");
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)
            .unwrap_or_else(|error| panic!("create {}: {error}", parent.display()));
    }
    std::fs::write(&out_path, format!("{text}\n"))
        .unwrap_or_else(|error| panic!("write {}: {error}", out_path.display()));
    println!("wrote {}", out_path.display());
}
