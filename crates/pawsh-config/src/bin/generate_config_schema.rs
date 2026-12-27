//! Deterministic generator binary for `assets/schema/config.schema.json`.
//!
//! Usage:
//! - `cargo run -p pawsh-config --bin generate-config-schema`
//!   writes `<workspace_root>/assets/schema/config.schema.json`
//! - `cargo run -p pawsh-config --bin generate-config-schema -- <custom-output-path>`
//!   writes to an explicit path.

use std::path::{Path, PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let output_path = std::env::args_os().nth(1).map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/schema/config.schema.json"),
        PathBuf::from,
    );

    let json = pawsh_config::schema::generate_config_schema_json();
    pawsh_core::fs::atomic_write(&output_path, json.as_bytes())?;
    Ok(())
}
