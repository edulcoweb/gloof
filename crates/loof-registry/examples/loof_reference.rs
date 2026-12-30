//! Writes `docs/loof-reference.md`: the human-readable
//! reference for every `document = "config"` param, generated from the registry — replaces the
//! documentary role of the retired config schema. Regenerate after any
//! `registry/config.toml` change with:
//!
//! ```sh
//! cargo run -p loof-registry --example loof_reference
//! ```
//!
//! `reference_markdown_is_up_to_date` (`tests/registry_tests.rs`) fails the build when this file
//! drifts from the compiled registry.

fn main() {
    let text = loof_registry::Registry.reference_markdown();

    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let out_path = manifest_dir.join("../../docs/loof-reference.md");
    std::fs::write(&out_path, text)
        .unwrap_or_else(|error| panic!("write {}: {error}", out_path.display()));
    println!("wrote {}", out_path.display());
}
