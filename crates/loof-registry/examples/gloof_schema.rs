//! Writes `schemas/gloof.schema.json`: the JSON Schema of `gloof.toml`
//! derived from the registry's `document = "config"` params, for TOML editors (Taplo / Even
//! Better TOML). Regenerate after any `registry/config.toml` change with:
//!
//! ```sh
//! cargo run -p loof-registry --features json --example gloof_schema
//! ```
//!
//! `gloof_schema_is_up_to_date` (`tests/registry_tests.rs`) fails the build when this file
//! drifts from the compiled registry.

fn main() {
    let text = loof_registry::Registry.config_json_schema_text();

    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let out_path = manifest_dir.join("../../schemas/gloof.schema.json");
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)
            .unwrap_or_else(|error| panic!("create {}: {error}", parent.display()));
    }
    std::fs::write(&out_path, text)
        .unwrap_or_else(|error| panic!("write {}: {error}", out_path.display()));
    println!("wrote {}", out_path.display());
}
